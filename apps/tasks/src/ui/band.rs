//! The command band (Processes): between the resource strip and the column header, 44 high with 8 below it, margins 0 16
//! 0 20. It shows the selection and what can be done to it: Close, End task, Efficiency mode, Priority, Open file
//! location, Properties and More. The row menu offers the same acts from the same plan, so a command is enabled or
//! refused for the same reason in both places. Every act goes through the commands (commands.rs), the executor and the
//! launcher; a disabled one keeps its reason as its tooltip and its note.

use std::path::PathBuf;

use oled_sys::i18n::S;
use oled_sysmon::ProcKey;
use oled_ui::gfx::image::IconBitmap;
use oled_ui::model::{IconRef, ListModel, RowKey, TableModel, TableOut};
use oled_ui::node::Text;
use oled_ui::widgets::{BandSelection, BarEntry, BarStyle, ButtonKind, CommandBar, CommandBarOut, CommandItem};
use oled_ui::{
    Anchor, CommandId, Event, EventCx, Glyph, LayoutCx, MenuItem, NodeId, PaintCx, RectP, UiLang, Widget, WidgetId,
};

use super::actions::{self, RowVerb};
use super::commands::{
    self, BAND_PRIORITY, CLOSE_ONLY, COLLAPSE_ROW, COLUMNS, COPY_PATH, EFFICIENCY, END_NOW, END_ONLY, END_TREE,
    EXPAND_ROW, GO_DETAILS, OPEN_PATH, PRIO_ABOVE, PRIO_BELOW, PRIO_HIGH, PRIO_LOW, PRIO_NORMAL, PRIO_RESTORE,
    PROPERTIES, RESTART_EXPLORER, SEARCH_ONLINE,
};
use super::details;
use super::pages;
use super::rows::RowKind;
use super::screen::TasksScreen;
use super::{grouped, order};
use crate::app::access::{self, MemberFacts};
use crate::app::exec::tune::{
    self, PriorityClass, RestartOutcome, RestartRefusal, RestartReq, TuneBatch, TuneDone, TuneOutcome, TuneRefusal,
    TuneTarget, TuneVerb,
};
use crate::app::exec::KillGuard;
use crate::model::classify::ImagePath;
use crate::model::view::Page;
use crate::strings::{k, t};

/// The band's widget.
pub const BAND: WidgetId = WidgetId(0x30);

/// The band's slot: the band is 44 high and 8 more are left below it (logical px).
pub const HEIGHT: i32 = 52;
const BAR_H: i32 = 44;
/// The margins left and right of the band (logical px).
const MARGIN_L: i32 = 20;
const MARGIN_R: i32 = 16;
/// The names a notice lists before it says how many more there are.
const NOTICE_NAMES: usize = 3;

/// A priority as the band shows it: one of the five levels it can set, or Realtime, which it only shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Set(PriorityClass),
    Realtime,
}

/// The level a base priority (the snapshot's) stands for: 4 is Low, 6 Below normal, 8 Normal, 10 Above normal, 13 High
/// and 24 Realtime; a value between takes the nearest level below it. None for a process with no priority read (0).
pub fn level_of(base_prio: i32) -> Option<Level> {
    Some(match base_prio {
        ..=0 => return None,
        1..=4 => Level::Set(PriorityClass::Idle),
        5..=6 => Level::Set(PriorityClass::BelowNormal),
        7..=8 => Level::Set(PriorityClass::Normal),
        9..=10 => Level::Set(PriorityClass::AboveNormal),
        11..=15 => Level::Set(PriorityClass::High),
        _ => Level::Realtime,
    })
}

/// The levels the band can set, highest first, each with its command and its name.
pub const LEVELS: [(PriorityClass, CommandId, S); 5] = [
    (PriorityClass::High, PRIO_HIGH, k::TASKS_BAND_LEVEL_HIGH),
    (PriorityClass::AboveNormal, PRIO_ABOVE, k::TASKS_BAND_LEVEL_ABOVE),
    (PriorityClass::Normal, PRIO_NORMAL, k::TASKS_BAND_LEVEL_NORMAL),
    (PriorityClass::BelowNormal, PRIO_BELOW, k::TASKS_BAND_LEVEL_BELOW),
    (PriorityClass::Idle, PRIO_LOW, k::TASKS_BAND_LEVEL_LOW),
];

/// The name of a level.
pub fn level_name(l: Level, lang: UiLang) -> Text {
    match l {
        Level::Realtime => t(lang, k::TASKS_BAND_LEVEL_REALTIME),
        Level::Set(c) => t(lang, LEVELS.iter().find(|e| e.0 == c).map_or(k::TASKS_BAND_LEVEL_NORMAL, |e| e.2)),
    }
}

/// The level a priority command sets.
pub fn class_of(id: CommandId) -> Option<PriorityClass> {
    LEVELS.iter().find(|e| e.1 == id).map(|e| e.0)
}

/// What the band knows of one selected row: its processes, what the rules say of them, and what it would act on.
#[derive(Clone, Debug)]
pub struct RowFacts {
    pub key: RowKey,
    pub kind: RowKind,
    pub verb: RowVerb,
    /// The app's name (a group) or the process's shown name.
    pub name: String,
    /// The image name of a process row.
    pub image: String,
    pub pid: Option<u32>,
    pub members: Vec<ProcKey>,
    /// Windows of the members, and how many of them do not respond.
    pub windows: u32,
    pub hung: u32,
    pub expandable: bool,
    pub expanded: bool,
    /// Every member is refused by the End rules: the reason of the first (None inside: nothing to say).
    pub end_refused: Option<Option<Text>>,
    /// Every member is refused by the rules of priority and efficiency mode: the reason of the first.
    pub tune_refused: Option<Option<Text>>,
    pub path: Option<PathBuf>,
    /// The level of the row's main process (the one owning its window, else the first).
    pub level: Option<Level>,
    /// Every member the rules allow is in efficiency mode (this session's book).
    pub eco: bool,
    /// The level this session found the process at, when it changed it.
    pub restore: Option<PriorityClass>,
    /// The members this session changed (what Restore acts on).
    pub restore_members: Vec<ProcKey>,
    /// The shell's key when it is one of the members.
    pub shell: Option<ProcKey>,
}

/// Whether one command is offered and, when it is not, why.
#[derive(Clone, Debug, PartialEq)]
pub struct Avail {
    pub enabled: bool,
    pub why: Option<Text>,
}

impl Avail {
    fn yes() -> Avail {
        Avail { enabled: true, why: None }
    }

    fn no(why: Option<Text>) -> Avail {
        Avail { enabled: false, why }
    }
}

/// What a selection offers: every command of the band and of the row menu, from the facts of its rows.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub close: Avail,
    pub end: Avail,
    pub end_now: Avail,
    pub end_tree: Avail,
    pub efficiency: Avail,
    /// The selection is in efficiency mode.
    pub eco_on: bool,
    pub priority: Avail,
    /// The level of the first row's main process.
    pub level: Option<Level>,
    /// Whether the five levels can be chosen (never at Realtime).
    pub levels: Avail,
    /// The level this session can put back.
    pub restore: Option<PriorityClass>,
    pub open_path: Avail,
    pub properties: Avail,
    pub search: Avail,
    pub copy_path: Avail,
    /// The selection is Windows Explorer, the shell: the restart is offered.
    pub restart: bool,
    pub expand: bool,
    pub collapse: bool,
}

fn first_why(rows: &[RowFacts], pick: impl Fn(&RowFacts) -> &Option<Option<Text>>) -> Option<Text> {
    rows.iter().find_map(|r| pick(r).clone().flatten())
}

/// The plan of a selection.
pub fn plan(rows: &[RowFacts], lang: UiLang) -> Plan {
    let one = rows.len() == 1;
    let note = |key| Some(t(lang, key));
    let nothing = || Avail::no(note(k::TASKS_BAND_WHY_NOTHING));
    if rows.is_empty() {
        let none = nothing();
        return Plan {
            close: none.clone(),
            end: none.clone(),
            end_now: none.clone(),
            end_tree: none.clone(),
            efficiency: none.clone(),
            eco_on: false,
            priority: none.clone(),
            level: None,
            levels: none.clone(),
            restore: None,
            open_path: none.clone(),
            properties: none.clone(),
            search: none.clone(),
            copy_path: none,
            restart: false,
            expand: false,
            collapse: false,
        };
    }
    let end_ok = rows.iter().any(|r| r.end_refused.is_none());
    let end_why = first_why(rows, |r| &r.end_refused);
    let end = if end_ok { Avail::yes() } else { Avail::no(end_why.clone()) };
    let close = if rows.iter().any(|r| r.verb == RowVerb::Close && r.end_refused.is_none()) {
        Avail::yes()
    } else if !end_ok {
        Avail::no(end_why.clone())
    } else if rows.iter().any(|r| r.hung > 0) {
        Avail::no(note(k::TASKS_BAND_WHY_HUNG))
    } else if rows.iter().any(|r| r.windows > 0) {
        // Its windows are there, but this row's verb is End (a member or a process of Tree or List): Close is the app's.
        Avail::no(note(k::TASKS_BAND_WHY_OWN_WINDOWS))
    } else {
        Avail::no(note(k::TASKS_BAND_WHY_NO_WINDOW))
    };
    let end_tree = if !rows.iter().any(|r| matches!(r.kind, RowKind::Proc(_))) {
        Avail::no(note(k::TASKS_BAND_WHY_TREE_GROUP))
    } else if rows.iter().any(|r| matches!(r.kind, RowKind::Proc(_)) && r.end_refused.is_none()) {
        Avail::yes()
    } else {
        Avail::no(end_why)
    };
    let tune_ok = rows.iter().any(|r| r.tune_refused.is_none());
    let tune = if tune_ok { Avail::yes() } else { Avail::no(first_why(rows, |r| &r.tune_refused)) };
    let level = rows.first().and_then(|r| r.level);
    let levels = if !tune_ok {
        tune.clone()
    } else if rows.iter().all(|r| r.level == Some(Level::Realtime)) {
        Avail::no(note(k::TASKS_BAND_WHY_REALTIME))
    } else {
        Avail::yes()
    };
    let eco_on = rows.iter().filter(|r| r.tune_refused.is_none()).all(|r| r.eco)
        && rows.iter().any(|r| r.tune_refused.is_none());
    let path_for = |has: bool| {
        if !one {
            Avail::no(note(k::TASKS_BAND_WHY_ONE_ONLY))
        } else if has {
            Avail::yes()
        } else {
            Avail::no(note(k::TASKS_BAND_WHY_NO_PATH))
        }
    };
    let has_path = rows.first().is_some_and(|r| r.path.is_some());
    let single = rows.first().filter(|_| one);
    // The row menu hides End now on Part of Windows rows; the band's menu is a menu pick, which the keyboard rule does
    // not refuse, so the plan refuses it here.
    let end_now = if end_ok && rows.iter().any(|r| r.verb == RowVerb::EndTask) {
        Avail::no(note(k::TASKS_BAND_WHY_END_NOW_WINDOWS))
    } else {
        end.clone()
    };
    Plan {
        close,
        end_now,
        end,
        end_tree,
        efficiency: tune.clone(),
        eco_on,
        priority: tune,
        level,
        levels,
        restore: rows.iter().find_map(|r| r.restore),
        open_path: path_for(has_path),
        properties: path_for(has_path),
        search: if one { Avail::yes() } else { Avail::no(note(k::TASKS_BAND_WHY_ONE_ONLY)) },
        copy_path: path_for(has_path),
        restart: single.is_some_and(|r| r.shell.is_some()),
        expand: single.is_some_and(|r| r.expandable && !r.expanded),
        collapse: single.is_some_and(|r| r.expandable && r.expanded),
    }
}

/// The reason text of a refusal of the priority and efficiency rules.
fn tune_why(r: TuneRefusal, key: ProcKey, g: &KillGuard, lang: UiLang) -> Option<Text> {
    match r {
        TuneRefusal::Rule(r) => access::why(r, key, g).map(|w| t(lang, w)),
        TuneRefusal::NotYours => Some(t(lang, k::TASKS_BAND_WHY_SESSION)),
        TuneRefusal::NeverTouch(_) => Some(t(lang, k::TASKS_BAND_WHY_NEVER)),
        TuneRefusal::Realtime => Some(t(lang, k::TASKS_BAND_WHY_REALTIME)),
        TuneRefusal::BookFull => Some(t(lang, k::TASKS_BAND_WHY_BOOK_FULL)),
        TuneRefusal::NothingToRestore => None,
    }
}

/// The row's name as the menu and the band say it: a group's label without its count, a process's image name.
pub fn name_of(s: &TasksScreen, kind: RowKind, key: RowKey, label: &str, members: usize) -> String {
    match kind {
        // The label the row shows (the name of its program); the image name only when the row has none.
        RowKind::Proc(_) if !label.is_empty() => label.to_string(),
        RowKind::Proc(p) => s.v.shown_name(key, p),
        _ => label.strip_suffix(&format!(" ({members})")).unwrap_or(label).to_string(),
    }
}

/// The facts of the rows of `keys`, in order; a row with no verb (a section, the hardware row, a ghost) or no
/// process is left out.
pub fn gather(s: &mut TasksScreen, keys: &[RowKey], lang: UiLang) -> Vec<RowFacts> {
    let guard = actions::guard_of(&s.p.actions, &s.v, s.deps.install_dir.as_deref());
    let mut out = Vec::new();
    let mut changed = false;
    for &key in keys {
        let model = s.table.model();
        let Some(i) = model.row_of(key) else { continue };
        let Some(r) = model.rows.get(i).cloned() else { continue };
        let label = model.name(i).to_string();
        let Some(verb) = actions::row_verb(&s.p.actions, &s.v, &r) else { continue };
        let members = actions::members_of(&s.p.actions, &r);
        let Some(&first) = members.first() else { continue };
        let frame = s.v.frame();
        let main = frame.windows.iter().find(|w| members.contains(&w.owner)).map_or(first, |w| w.owner);
        let (windows, hung) = frame
            .windows
            .iter()
            .filter(|w| members.contains(&w.owner))
            .fold((0u32, 0u32), |(n, h), w| (n + 1, h + u32::from(w.hung)));
        let path = std::iter::once(main).chain(members.iter().copied()).find_map(|m| match frame.paths.get(m) {
            Some(ImagePath::Path(p)) => Some(PathBuf::from(&**p)),
            _ => None,
        });
        let level =
            s.p.facts
                .class(main)
                .map(details::level_of_class)
                .or_else(|| s.v.procs().find(main).and_then(|p| level_of(p.base_prio)));
        // The rules, member by member: a row is refused when every member is.
        let (mut end_first, mut tune_first) = (None, None);
        let (mut end_all, mut tune_all) = (true, true);
        let mut allowed: Vec<ProcKey> = Vec::new();
        for m in &members {
            let probe = s.p.actions.probe(*m);
            let f: MemberFacts = access::facts(*m, s.v.procs(), &s.v.frame().paths, &s.deps.system_root, probe);
            match access::menu_refusal(&f, &guard) {
                Some(r) => {
                    end_first.get_or_insert((r, *m));
                }
                None => end_all = false,
            }
            match tune::menu_refusal(&f, &guard) {
                Some(r) => {
                    tune_first.get_or_insert((r, *m));
                }
                None => {
                    tune_all = false;
                    allowed.push(*m);
                }
            }
        }
        let end_refused = end_all.then(|| end_first.and_then(|(r, m)| access::why(r, m, &guard).map(|w| t(lang, w))));
        let tune_refused = tune_all.then(|| tune_first.and_then(|(r, m)| tune_why(r, m, &guard, lang)));
        let entries: Vec<_> = members.iter().map(|m| (*m, s.deps.exec.undo_entry(*m))).collect();
        for (m, e) in &entries {
            changed |= s.p.actions.set_eco(&[*m], e.is_some_and(|e| e.efficiency()));
        }
        // The reader's word on a process is fresher than this session's book; the book speaks where it has said none.
        let eco = !allowed.is_empty()
            && allowed.iter().all(|m| {
                s.p.facts
                    .efficiency(*m)
                    .unwrap_or_else(|| entries.iter().any(|(k, e)| k == m && e.is_some_and(|e| e.efficiency())))
            });
        let restore =
            entries.iter().find(|(m, e)| *m == main && e.is_some()).or_else(|| entries.iter().find(|e| e.1.is_some()));
        let restore = restore.and_then(|(_, e)| e.map(|e| e.first.class));
        let restore_members = entries.iter().filter(|(_, e)| e.is_some()).map(|(m, _)| *m).collect();
        let (image, pid) = match r.kind {
            RowKind::Proc(p) => {
                let mut n = String::new();
                s.v.proc_name(p, &mut n);
                (n, Some(p.pid))
            }
            _ => (String::new(), None),
        };
        out.push(RowFacts {
            key,
            kind: r.kind,
            verb,
            name: name_of(s, r.kind, key, &label, members.len()),
            image,
            pid,
            windows,
            hung,
            expandable: r.expandable,
            expanded: r.expanded,
            end_refused,
            tune_refused,
            path,
            level,
            eco,
            restore,
            restore_members,
            shell: guard.shell.filter(|sh| members.contains(sh)),
            members,
        });
    }
    s.p.band.pipeline |= changed;
    out
}

/// The picture the table's row shows for the one selected row (the program's own icon, else its placeholder tile);
/// none for no row or several, where the band keeps its glyph.
fn selection_icon(s: &TasksScreen, keys: &[RowKey]) -> Option<(IconRef, IconBitmap)> {
    let [key] = keys else { return None };
    let model = s.table.model();
    let e = model.rows.get(model.row_of(*key)?)?;
    let r = model.icon_ref(e)?;
    Some((r, model.icon(r, 0)?.clone()))
}

/// The selection slot of the band: its icon, its name and the number of processes.
pub fn selection_of(rows: &[RowFacts], lang: UiLang) -> Option<BandSelection> {
    let subst = |key, args: &[(&str, &str)]| Text::from(oled_sys::i18n::subst(&t(lang, key), args));
    match rows {
        [] => None,
        [r] => {
            let count = matches!(r.kind, RowKind::Group(_)).then(|| match r.members.len() {
                1 => t(lang, k::TASKS_BAND_COUNT_ONE),
                n => subst(k::TASKS_BAND_COUNT_N, &[("n", &n.to_string())]),
            });
            let glyph = if matches!(r.kind, RowKind::Group(_)) { Glyph::Window } else { Glyph::Executable };
            Some(BandSelection { glyph, name: Text::from(r.name.clone()), count })
        }
        many => {
            let procs: usize = many.iter().map(|r| r.members.len()).sum();
            let count = match procs {
                1 => t(lang, k::TASKS_BAND_COUNT_ONE),
                n => subst(k::TASKS_BAND_COUNT_N, &[("n", &n.to_string())]),
            };
            Some(BandSelection {
                glyph: Glyph::Window,
                name: subst(k::TASKS_BAND_MANY, &[("n", &many.len().to_string())]),
                count: Some(count),
            })
        }
    }
}

fn subst(lang: UiLang, key: S, args: &[(&str, &str)]) -> Text {
    Text::from(oled_sys::i18n::subst(&t(lang, key), args))
}

/// The tooltip of Close: what it closes, or why it cannot.
fn close_tip(rows: &[RowFacts], p: &Plan, lang: UiLang) -> Text {
    if !p.close.enabled {
        return p.close.why.clone().unwrap_or_else(|| Text::from(""));
    }
    match rows {
        [r] if r.windows == 1 => subst(lang, k::TASKS_BAND_TIP_CLOSE_1, &[("name", &r.name)]),
        [r] => subst(lang, k::TASKS_BAND_TIP_CLOSE_N, &[("name", &r.name), ("n", &r.windows.to_string())]),
        _ => t(lang, k::TASKS_BAND_TIP_CLOSE_MANY),
    }
}

fn end_tip(rows: &[RowFacts], p: &Plan, lang: UiLang) -> Text {
    if !p.end.enabled {
        return p.end.why.clone().unwrap_or_else(|| Text::from(""));
    }
    match rows {
        // Part of Windows: what the row menu's End task says it risks.
        [r] if r.verb == RowVerb::EndTask => {
            let risk = t(lang, k::TASKS_VERB_END_TASK_DESC);
            subst(lang, k::TASKS_BAND_TIP_END_TASK, &[("name", &r.name), ("risk", &risk)])
        }
        [r] => subst(lang, k::TASKS_BAND_TIP_END, &[("name", &r.name)]),
        _ => subst(lang, k::TASKS_BAND_TIP_END_MANY, &[("n", &rows.len().to_string())]),
    }
}

/// A menu row for a command of the plan: disabled with its reason as the note.
fn row(id: CommandId, label: Text, glyph: Option<Glyph>, chord: Option<Text>, a: &Avail) -> MenuItem {
    MenuItem::Custom {
        id,
        label,
        glyph,
        chord,
        enabled: a.enabled,
        checked: None,
        note: if a.enabled { None } else { a.why.clone() },
        danger: false,
    }
}

/// The five levels with the current one checked, and Restore when this session changed the level.
pub fn priority_items(p: &Plan, lang: UiLang) -> Vec<MenuItem> {
    let mut v: Vec<MenuItem> = LEVELS
        .iter()
        .map(|(class, id, key)| MenuItem::Custom {
            id: *id,
            label: t(lang, *key),
            glyph: None,
            chord: None,
            enabled: p.levels.enabled,
            checked: Some(p.level == Some(Level::Set(*class))),
            note: if p.levels.enabled { None } else { p.levels.why.clone() },
            danger: false,
        })
        .collect();
    if let Some(class) = p.restore {
        v.push(MenuItem::Separator);
        let name = level_name(Level::Set(class), lang);
        let label = subst(lang, k::TASKS_BAND_RESTORE, &[("level", &name)]);
        v.push(row(PRIO_RESTORE, label, None, None, &Avail::yes()));
    }
    v
}

/// The Efficiency mode row: checked while the selection is in it.
pub fn efficiency_item(p: &Plan, lang: UiLang) -> MenuItem {
    let mut item = row(EFFICIENCY, t(lang, k::TASKS_BAND_EFFICIENCY), Some(Glyph::CmdEfficiency), None, &p.efficiency);
    if let MenuItem::Custom { checked, .. } = &mut item {
        *checked = Some(p.eco_on);
    }
    item
}

/// The Priority submenu of the row menu.
pub fn priority_submenu(p: &Plan, lang: UiLang) -> MenuItem {
    let label = match p.level {
        Some(l) => subst(lang, k::TASKS_BAND_PRIORITY, &[("level", &level_name(l, lang))]),
        None => t(lang, k::TASKS_BAND_PRIORITY_PLAIN),
    };
    if p.priority.enabled {
        return MenuItem::Submenu { label, glyph: Some(Glyph::CmdPriority), items: priority_items(p, lang) };
    }
    row(BAND_PRIORITY, label, Some(Glyph::CmdPriority), None, &p.priority)
}

/// The More menu's own items: Search online, Copy path and Go to details | End process tree, End now | Restart Explorer.
fn more_items(p: &Plan, lang: UiLang, page: Page) -> Vec<MenuItem> {
    let mut v = vec![
        row(SEARCH_ONLINE, t(lang, k::TASKS_BAND_SEARCH_ONLINE), Some(Glyph::LineGlobe), None, &p.search),
        row(COPY_PATH, t(lang, k::TASKS_BAND_COPY_PATH), Some(Glyph::CmdCopy), None, &p.copy_path),
    ];
    if page == Page::Details {
        v.push(row(COLUMNS, t(lang, k::TASKS_BAND_COLUMNS), Some(Glyph::CmdView), None, &Avail::yes()));
    } else if pages::entry(Page::Details).built {
        v.push(row(GO_DETAILS, t(lang, k::TASKS_BAND_GO_DETAILS), Some(Glyph::PageDetails), None, &Avail::yes()));
    }
    v.push(MenuItem::Separator);
    for (id, label, a) in [
        (END_TREE, t(lang, k::TASKS_VERB_END_TREE), &p.end_tree),
        (END_NOW, oled_ui::verbs::Verb::EndNow.label(lang), &p.end_now),
    ] {
        let mut item = row(id, label, None, None, a);
        if let MenuItem::Custom { danger, .. } = &mut item {
            *danger = true;
        }
        v.push(item);
    }
    if p.restart {
        v.push(MenuItem::Separator);
        v.push(row(
            RESTART_EXPLORER,
            t(lang, k::TASKS_BAND_RESTART_EXPLORER),
            Some(Glyph::Restart),
            None,
            &Avail::yes(),
        ));
    }
    v
}

/// The band: the kit's command band and what the screen last worked out for it.
#[derive(Default)]
pub struct BandState {
    bar: Option<CommandBar>,
    /// The band's place after the last layout (physical px): what a new fill of the bar repaints.
    rect: RectP,
    /// What the bar was last filled for: the selection, the frame and the tune counter.
    sig: Option<(Vec<RowKey>, u64, u64, u64)>,
    /// Counts the outcomes of tune batches: a change of the book is a reason to fill the bar again.
    epoch: u64,
    /// The Status column has to be built again: a mark of efficiency mode changed.
    pipeline: bool,
}

impl BandState {
    /// The reader told something new about a process: the bar is filled again.
    pub fn note_facts(&mut self) {
        self.epoch += 1;
    }

    /// The bar's commands after the last layout (tests read it).
    pub fn bar(&self) -> Option<&CommandBar> {
        self.bar.as_ref()
    }

    /// The last Altro menu's own rows are built by the screen; this only tells the bar its menu closed, and repaints
    /// the button that showed it open.
    pub fn on_menu_closed(&mut self, cx: &mut EventCx) {
        if let Some(b) = self.bar.as_mut() {
            b.damage_open(cx);
            b.set_open(None);
            b.set_more_open(false);
        }
    }

    pub fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Option<CommandBarOut> {
        self.bar.as_mut()?.event(cx, ev)
    }
}

/// The bar, built on first use: every button at its place, filled by sync.
fn ensure(st: &mut BandState, lang: UiLang) -> &mut CommandBar {
    st.bar.get_or_insert_with(|| {
        let item = |id, glyph, key, kind| CommandItem::new(id, glyph, t(lang, key), kind);
        let entries = vec![
            BarEntry::Item(item(CLOSE_ONLY, Glyph::CmdCloseWindow, k::TASKS_BAND_CLOSE_PLAIN, ButtonKind::Command)),
            BarEntry::Item(item(END_ONLY, Glyph::CmdEndTask, k::TASKS_BAND_END, ButtonKind::Destructive)),
            BarEntry::Item(
                item(EFFICIENCY, Glyph::CmdEfficiency, k::TASKS_BAND_EFFICIENCY, ButtonKind::Toggle).fold(1),
            ),
            BarEntry::Item(
                item(BAND_PRIORITY, Glyph::CmdPriority, k::TASKS_BAND_PRIORITY_PLAIN, ButtonKind::Menu).fold(2),
            ),
            BarEntry::Item(item(OPEN_PATH, Glyph::LineFolder, k::TASKS_BAND_OPEN_PATH, ButtonKind::Command).fold(3)),
            BarEntry::Item(item(PROPERTIES, Glyph::LineInfo, k::TASKS_BAND_PROPERTIES, ButtonKind::Command).fold(4)),
            BarEntry::More,
        ];
        let mut bar = CommandBar::new(BAND, BarStyle::Band, entries);
        bar.set_name(t(lang, k::TASKS_BAND_NAME));
        bar.set_empty_text(Some(t(lang, k::TASKS_BAND_EMPTY)));
        bar
    })
}

/// The selected rows' keys in table order (no focused-row fallback: nothing selected is the empty band).
pub(crate) fn selection_keys(s: &TasksScreen) -> Vec<RowKey> {
    let mut keys = Vec::new();
    s.table.selection().for_each(s.table.model(), &mut |_, key| keys.push(key));
    keys
}

/// The node F6 gives the focus to: the first button of the bar that can take it, else the More button; None while the
/// band shows nothing but its sentence.
pub fn focus_node(s: &TasksScreen) -> Option<NodeId> {
    if !details::hosts_band(s.chrome.page()) {
        return None;
    }
    let bar = s.p.band.bar.as_ref()?;
    let first = bar.visible().into_iter().find(|id| bar.item(*id).is_some_and(|it| it.enabled));
    first.and_then(|id| bar.node_of(id)).or_else(|| bar.visible().first().and_then(|_| bar.more_node()))
}

/// Lays the band out at `rect`; returns the height it took (physical px): none on a page that has no band.
pub fn layout(s: &mut TasksScreen, cx: &mut LayoutCx, rect: RectP) -> i32 {
    if !details::hosts_band(s.chrome.page()) {
        return 0;
    }
    let lang = s.deps.lang;
    let bar = ensure(&mut s.p.band, lang);
    let r = RectP { l: rect.l + cx.px(MARGIN_L), t: rect.t, r: rect.r - cx.px(MARGIN_R), b: rect.t + cx.px(BAR_H) };
    bar.layout(cx, r);
    s.p.band.rect = RectP { b: rect.t + cx.px(HEIGHT), ..rect };
    cx.px(HEIGHT)
}

pub fn paint(s: &TasksScreen, cx: &mut PaintCx) {
    if !details::hosts_band(s.chrome.page()) {
        return;
    }
    if let Some(bar) = s.p.band.bar.as_ref() {
        bar.paint(cx);
    }
}

/// The end of every call: fills the bar again when the selection, the frame or the book changed.
pub fn sync(s: &mut TasksScreen, cx: &mut EventCx) {
    if !details::hosts_band(s.chrome.page()) {
        return;
    }
    let keys = selection_keys(s);
    let icon = selection_icon(s, &keys);
    let icon_sig = icon.as_ref().map_or(0, |(r, b)| (u64::from(r.0) + 1) << 32 | u64::from(b.width));
    let sig = (keys, s.v.frame().seq, s.p.band.epoch, icon_sig);
    if s.p.band.sig.as_ref() == Some(&sig) {
        return;
    }
    let lang = cx.lang();
    let rows = gather(s, &sig.0, lang);
    let p = plan(&rows, lang);
    s.p.band.sig = Some(sig);
    let (close_tip, end_tip) = (close_tip(&rows, &p, lang), end_tip(&rows, &p, lang));
    let del = oled_ui::verbs::Verb::Close.chord().map(|c| Text::from(c.label(lang)));
    // Del is named only where it does what the button does: it closes a selection whose every row closes and ends one
    // row that ends; it ends the End rows of a mixed selection too, and it is refused on Part of Windows.
    let del_close = !rows.is_empty() && rows.iter().all(|r| r.verb == RowVerb::Close);
    let del_end = matches!(rows.as_slice(), [r] if r.verb == RowVerb::End);
    let name = rows.first().map(|r| r.name.clone()).unwrap_or_default();
    let close_label = match rows.as_slice() {
        [r] => subst(lang, k::TASKS_BAND_CLOSE, &[("name", &r.name)]),
        _ => t(lang, k::TASKS_BAND_CLOSE_PLAIN),
    };
    let selection = selection_of(&rows, lang);
    let bar = ensure(&mut s.p.band, lang);
    bar.set_selection(selection);
    bar.set_selection_icon(icon.map(|(_, b)| b));
    let tip = |a: &Avail, ok: Text| if a.enabled { ok } else { a.why.clone().unwrap_or_else(|| Text::from("")) };
    if let Some(it) = bar.item_mut(CLOSE_ONLY) {
        it.label = close_label;
        it.enabled = p.close.enabled;
        it.tip = close_tip;
        it.shortcut = del.clone().filter(|_| del_close);
    }
    if let Some(it) = bar.item_mut(END_ONLY) {
        it.enabled = p.end.enabled;
        it.tip = end_tip;
        it.shortcut = del.filter(|_| del_end);
    }
    if let Some(it) = bar.item_mut(EFFICIENCY) {
        it.enabled = p.efficiency.enabled;
        it.on = p.eco_on;
        it.tip =
            tip(&p.efficiency, t(lang, if p.eco_on { k::TASKS_BAND_TIP_EFF_ON } else { k::TASKS_BAND_TIP_EFF_OFF }));
    }
    let level_label = match p.level {
        Some(l) => subst(lang, k::TASKS_BAND_PRIORITY, &[("level", &level_name(l, lang))]),
        None => t(lang, k::TASKS_BAND_PRIORITY_PLAIN),
    };
    if let Some(it) = bar.item_mut(BAND_PRIORITY) {
        it.label = level_label;
        it.enabled = p.priority.enabled;
        it.tip = tip(&p.priority, t(lang, k::TASKS_BAND_TIP_PRIORITY));
        it.submenu = priority_items(&p, lang);
    }
    if let Some(it) = bar.item_mut(OPEN_PATH) {
        it.enabled = p.open_path.enabled;
        it.tip = tip(&p.open_path, subst(lang, k::TASKS_BAND_TIP_OPEN_PATH, &[("name", &name)]));
    }
    if let Some(it) = bar.item_mut(PROPERTIES) {
        it.enabled = p.properties.enabled;
        it.tip = tip(&p.properties, t(lang, k::TASKS_BAND_TIP_PROPERTIES));
    }
    // Filled again at every sample: only the band is repainted (a page switch repaints the rest).
    cx.relayout_nodes();
    cx.damage(s.p.band.rect);
    // The Status column follows the book of the rows just read.
    if std::mem::take(&mut s.p.band.pipeline) {
        let now = cx.now_ms();
        s.run_pipeline(cx, now);
    }
}

/// A tune batch for `rows`: one target per row, each with its members (Restore: the ones this session changed).
fn submit_tune(s: &mut TasksScreen, rows: &[RowFacts], verb: TuneVerb) {
    let targets: Vec<TuneTarget> = rows
        .iter()
        .filter(|r| r.tune_refused.is_none())
        .filter_map(|r| {
            let members = if verb == TuneVerb::Restore { r.restore_members.clone() } else { r.members.clone() };
            (!members.is_empty()).then_some(TuneTarget { row: r.key, members })
        })
        .collect();
    if targets.is_empty() {
        return;
    }
    let guard = actions::guard_of(&s.p.actions, &s.v, s.deps.install_dir.as_deref());
    s.deps.exec.tune(TuneBatch { verb, targets, guard });
}

/// A notice for a failed act of the launcher.
pub(crate) fn open_failed(s: &mut TasksScreen, cx: &mut EventCx, code: u32) {
    let text = subst(cx.lang(), k::TASKS_BAND_NOTE_OPEN_FAILED, &[("code", &code.to_string())]);
    s.notices.show(cx, text, None);
}

/// The commands of the band and of the row menu that act on the selection (or on the rows of the open menu).
pub fn on_command(s: &mut TasksScreen, cx: &mut EventCx, id: CommandId) {
    let lang = cx.lang();
    // The rows of the open band menu (or of a row menu), else the selection: never the focused row.
    let keys = s.p.actions.take_menu().unwrap_or_else(|| selection_keys(s));
    let rows = gather(s, &keys, lang);
    if rows.is_empty() {
        return;
    }
    let p = plan(&rows, lang);
    let one = rows.first().filter(|_| rows.len() == 1);
    match id {
        EFFICIENCY if p.efficiency.enabled => submit_tune(s, &rows, TuneVerb::Efficiency(!p.eco_on)),
        PRIO_RESTORE if p.restore.is_some() => submit_tune(s, &rows, TuneVerb::Restore),
        _ if class_of(id).is_some() && p.levels.enabled => {
            if let Some(class) = class_of(id) {
                submit_tune(s, &rows, TuneVerb::Priority(class));
            }
        }
        OPEN_PATH if p.open_path.enabled => {
            if let Some(path) = one.and_then(|r| r.path.clone()) {
                if let Err(code) = s.deps.launcher.open_location(&path) {
                    open_failed(s, cx, code);
                }
            }
        }
        PROPERTIES if p.properties.enabled => {
            if let Some(path) = one.and_then(|r| r.path.clone()) {
                if let Err(code) = s.deps.launcher.show_properties(&path) {
                    open_failed(s, cx, code);
                }
            }
        }
        SEARCH_ONLINE if p.search.enabled => {
            if let Some(r) = one {
                let suffix = t(lang, k::TASKS_BAND_SEARCH_SUFFIX);
                if let Err(code) = s.deps.launcher.open_url(&crate::app::launch::search_url(&r.name, &suffix)) {
                    open_failed(s, cx, code);
                }
            }
        }
        COPY_PATH if p.copy_path.enabled => {
            if let Some(path) = one.and_then(|r| r.path.as_ref()) {
                cx.clipboard().set_text(&path.to_string_lossy());
            }
        }
        RESTART_EXPLORER if p.restart => {
            if let Some((r, shell)) = one.and_then(|r| r.shell.map(|sh| (r, sh))) {
                let guard = actions::guard_of(&s.p.actions, &s.v, s.deps.install_dir.as_deref());
                s.deps.exec.restart_explorer(RestartReq { row: r.key, shell, guard });
            }
        }
        GO_DETAILS if pages::entry(Page::Details).built && s.chrome.page() == Page::Processes => {
            let target = one.and_then(|r| details::main_of(s, &r.members));
            details::go_to(s, cx, target);
        }
        EXPAND_ROW | COLLAPSE_ROW => {
            if let Some(r) = one {
                let open = id == EXPAND_ROW;
                let out = TableOut::ExpandRequested(r.key, open);
                if grouped::on_table_out(cx, &mut s.p.grouped, &out, &s.deps.state) {
                    let now = cx.now_ms();
                    s.run_pipeline(cx, now);
                }
            }
        }
        _ => {}
    }
}

/// What the bar asked for: a command, the Priority menu or the More menu.
pub fn on_out(s: &mut TasksScreen, cx: &mut EventCx, out: CommandBarOut) {
    let lang = cx.lang();
    match out {
        CommandBarOut::Command(id) => commands::dispatch(s, cx, id),
        CommandBarOut::OpenMenu(id, rect) => {
            let keys = selection_keys(s);
            let p = plan(&gather(s, &keys, lang), lang);
            s.p.actions.set_menu(keys);
            cx.open_menu(priority_items(&p, lang), Anchor::Below(rect));
            order::note_menu_open(&mut s.p.order);
            if let Some(b) = s.p.band.bar.as_mut() {
                b.set_open(Some(id));
                b.damage_open(cx);
            }
        }
        CommandBarOut::OpenMore(rect) => {
            let keys = selection_keys(s);
            let p = plan(&gather(s, &keys, lang), lang);
            s.p.actions.set_menu(keys);
            s.p.details.set_more(rect);
            let page = s.chrome.page();
            let Some(bar) = s.p.band.bar.as_mut() else { return };
            let items = bar.more_menu(more_items(&p, lang, page));
            bar.set_more_open(true);
            bar.damage_open(cx);
            cx.open_menu(items, Anchor::Below(rect));
            order::note_menu_open(&mut s.p.order);
        }
    }
}

/// The notice of a tune batch: the worst thing that happened (Failed, then NeedsAdmin, then Refused) and the processes
/// it happened to, or None when every change was made (or its process was gone). Pure.
pub fn tune_notice(
    outcomes: &[(ProcKey, TuneOutcome)],
    name: &dyn Fn(ProcKey) -> String,
    why: &dyn Fn(TuneRefusal, ProcKey) -> Option<Text>,
    lang: UiLang,
) -> Option<Text> {
    let rank = |o: &TuneOutcome| match o {
        TuneOutcome::Failed(_) => 3,
        TuneOutcome::NeedsAdmin => 2,
        TuneOutcome::Refused(TuneRefusal::NothingToRestore) => 0,
        TuneOutcome::Refused(_) => 1,
        _ => 0,
    };
    let worst = outcomes.iter().map(|o| rank(&o.1)).max().unwrap_or(0);
    if worst == 0 {
        return None;
    }
    let hit: Vec<&(ProcKey, TuneOutcome)> = outcomes.iter().filter(|o| rank(&o.1) == worst).collect();
    let mut names: Vec<String> = Vec::new();
    for (key, _) in &hit {
        let n = name(*key);
        if !n.is_empty() && !names.contains(&n) {
            names.push(n);
        }
    }
    let shown = names.iter().take(NOTICE_NAMES).cloned().collect::<Vec<_>>().join(", ");
    let more = names.len().saturating_sub(NOTICE_NAMES);
    let names = if more > 0 {
        format!("{shown} {}", oled_sys::i18n::subst(&t(lang, k::TASKS_ROW_MORE), &[("n", &more.to_string())]))
    } else {
        shown
    };
    let first = hit.first()?;
    Some(match first.1 {
        TuneOutcome::Failed(code) => {
            subst(lang, k::TASKS_BAND_NOTE_FAILED, &[("names", &names), ("code", &code.to_string())])
        }
        TuneOutcome::NeedsAdmin => subst(lang, k::TASKS_BAND_NOTE_ADMIN, &[("names", &names)]),
        TuneOutcome::Refused(r) => {
            let reason = why(r, first.0)?;
            subst(lang, k::TASKS_BAND_NOTE_REFUSED, &[("names", &names), ("why", &reason)])
        }
        _ => return None,
    })
}

/// The notice of a restart of Explorer; None when it came back (or started again) or was not there to end.
pub fn restart_notice(o: RestartOutcome, shell: ProcKey, g: &KillGuard, lang: UiLang) -> Option<Text> {
    let code = |key, c: u32| subst(lang, key, &[("code", &c.to_string())]);
    match o {
        RestartOutcome::Back | RestartOutcome::Started | RestartOutcome::Gone => None,
        RestartOutcome::Slow => Some(t(lang, k::TASKS_BAND_RESTART_SLOW)),
        RestartOutcome::NeedsAdmin => Some(t(lang, k::TASKS_WHY_ADMIN)),
        RestartOutcome::Failed(c) => Some(code(k::TASKS_BAND_RESTART_FAILED, c)),
        RestartOutcome::NoShell(c) => Some(code(k::TASKS_BAND_RESTART_NO_SHELL, c)),
        RestartOutcome::Refused(RestartRefusal::NotShell) => Some(t(lang, k::TASKS_BAND_RESTART_NOT_SHELL)),
        RestartOutcome::Refused(RestartRefusal::Elevated) => Some(t(lang, k::TASKS_BAND_RESTART_ELEVATED)),
        RestartOutcome::Refused(RestartRefusal::Busy) => Some(t(lang, k::TASKS_BAND_RESTART_BUSY)),
        RestartOutcome::Refused(RestartRefusal::Rule(r)) => access::why(r, shell, g).map(|w| t(lang, w)),
    }
}

/// A tune batch or a restart came back (AppMsg): the Status column follows the book, a refusal or a failure is said in the
/// notice line, and the bar is filled again.
pub fn on_tune_done(s: &mut TasksScreen, cx: &mut EventCx, m: TuneDone) {
    let lang = cx.lang();
    let guard = actions::guard_of(&s.p.actions, &s.v, s.deps.install_dir.as_deref());
    let notice = match &m {
        TuneDone::Process { members, .. } => {
            for (key, _) in members {
                let on = s.deps.exec.undo_entry(*key).is_some_and(|e| e.efficiency());
                s.p.actions.set_eco(&[*key], on);
                // What the reader saw before the change is stale: it reads the process again.
                s.p.facts.set(*key, None);
            }
            let name = |k: ProcKey| {
                let mut n = String::new();
                s.v.proc_name(k, &mut n);
                n
            };
            tune_notice(members, &name, &|r, k| tune_why(r, k, &guard, lang), lang)
        }
        TuneDone::Explorer { outcome, .. } => {
            restart_notice(*outcome, guard.shell.unwrap_or(ProcKey { pid: 0, created: 0 }), &guard, lang)
        }
    };
    if let Some(text) = notice {
        s.notices.show(cx, text, None);
    }
    s.p.band.epoch += 1;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::access::Refusal;

    fn key(pid: u32) -> ProcKey {
        ProcKey { pid, created: u64::from(pid) }
    }

    #[test]
    fn base_priorities_map_to_the_six_levels() {
        let set = |c| Some(Level::Set(c));
        for (base, want) in [
            (4, set(PriorityClass::Idle)),
            (6, set(PriorityClass::BelowNormal)),
            (8, set(PriorityClass::Normal)),
            (10, set(PriorityClass::AboveNormal)),
            (13, set(PriorityClass::High)),
            (24, Some(Level::Realtime)),
            (7, set(PriorityClass::Normal)),
            (9, set(PriorityClass::AboveNormal)),
            (0, None),
            (-1, None),
        ] {
            assert_eq!(level_of(base), want, "base priority {base}");
        }
        assert!(LEVELS.len() == 5, "Realtime is never a level to choose");
    }

    #[test]
    fn a_level_command_names_one_level() {
        for (class, id, _) in LEVELS {
            assert_eq!(class_of(id), Some(class));
        }
        assert_eq!(class_of(EFFICIENCY), None);
    }

    fn names(k: ProcKey) -> String {
        format!("p{}", k.pid)
    }

    fn reasons(r: TuneRefusal, _: ProcKey) -> Option<Text> {
        Some(Text::from(match r {
            TuneRefusal::NotYours => "not yours",
            _ => "rule",
        }))
    }

    #[test]
    fn a_notice_says_the_worst_outcome_and_who_it_hit() {
        let lang = UiLang::EN;
        let say = |o: &[(ProcKey, TuneOutcome)]| tune_notice(o, &names, &reasons, lang).map(|t| t.to_string());
        let done = TuneOutcome::Done(tune::Reading { class: tune::Class::Realtime, throttle: None });
        assert_eq!(say(&[(key(1), done)]), None, "a change that was made says nothing");
        assert_eq!(say(&[(key(1), TuneOutcome::Gone)]), None, "a process that is gone says nothing");
        assert_eq!(say(&[(key(1), TuneOutcome::Refused(TuneRefusal::NothingToRestore))]), None);
        assert_eq!(
            say(&[(key(1), done), (key(2), TuneOutcome::Refused(TuneRefusal::NotYours))]).as_deref(),
            Some("Not changed for p2: not yours")
        );
        assert_eq!(
            say(&[(key(1), TuneOutcome::NeedsAdmin), (key(2), TuneOutcome::Refused(TuneRefusal::NotYours))]).as_deref(),
            Some("Not changed for p1: needs administrator rights"),
            "needing administrator rights outranks a refusal"
        );
        assert_eq!(
            say(&[(key(1), TuneOutcome::NeedsAdmin), (key(2), TuneOutcome::Failed(87))]).as_deref(),
            Some("Couldn't change p2 (87)"),
            "a failure outranks both"
        );
        let many: Vec<_> = (1..=5).map(|p| (key(p), TuneOutcome::Refused(TuneRefusal::NotYours))).collect();
        assert_eq!(say(&many).as_deref(), Some("Not changed for p1, p2, p3 +2: not yours"));
        let twice = [(key(1), TuneOutcome::NeedsAdmin), (key(1), TuneOutcome::NeedsAdmin)];
        assert_eq!(say(&twice).as_deref(), Some("Not changed for p1: needs administrator rights"), "each name once");
    }

    #[test]
    fn the_italian_notice_is_italian() {
        let o = [(key(1), TuneOutcome::Refused(TuneRefusal::NotYours))];
        let t = tune_notice(&o, &names, &reasons, UiLang::IT).map(|t| t.to_string());
        assert_eq!(t.as_deref(), Some("Non modificato per p1: not yours"));
    }

    fn guard() -> KillGuard {
        KillGuard {
            helper: oled_sys::admin::policy::HelperFacts {
                self_pid: 1,
                parent: key(0),
                session: 1,
                dock_family: [None; 4],
            },
            own_chain: Vec::new(),
            shell: None,
        }
    }

    #[test]
    fn a_restart_that_worked_says_nothing() {
        let lang = UiLang::EN;
        let g = guard();
        let say = |o| restart_notice(o, key(1), &g, lang).map(|t| t.to_string());
        for o in [RestartOutcome::Back, RestartOutcome::Started, RestartOutcome::Gone] {
            assert_eq!(say(o), None, "{o:?}");
        }
        assert_eq!(say(RestartOutcome::Slow).as_deref(), Some("Explorer is slow to come back: give it a moment"));
        assert_eq!(say(RestartOutcome::Failed(5)).as_deref(), Some("Couldn't restart Explorer (5)"));
        assert_eq!(
            say(RestartOutcome::Refused(RestartRefusal::Busy)).as_deref(),
            Some("Explorer is already restarting")
        );
        assert_eq!(
            say(RestartOutcome::Refused(RestartRefusal::Rule(Refusal::Shell))).as_deref(),
            Some("The taskbar and desktop would close")
        );
    }

    fn facts(refused: Option<Option<Text>>, tune: Option<Option<Text>>) -> RowFacts {
        RowFacts {
            key: RowKey(1),
            kind: RowKind::Hardware,
            verb: RowVerb::End,
            name: "x".into(),
            image: String::new(),
            pid: None,
            members: vec![key(1)],
            windows: 0,
            hung: 0,
            expandable: false,
            expanded: false,
            end_refused: refused,
            tune_refused: tune,
            path: Some(PathBuf::from("C:\\x\\x.exe")),
            level: Some(Level::Set(PriorityClass::Normal)),
            eco: false,
            restore: None,
            restore_members: Vec::new(),
            shell: None,
        }
    }

    #[test]
    fn a_selection_of_refused_rows_is_refused_and_a_mixed_one_is_not() {
        let lang = UiLang::EN;
        let no = Some(Some(Text::from("nope")));
        let all = plan(&[facts(no.clone(), no.clone()), facts(no.clone(), no.clone())], lang);
        assert!(!all.end.enabled && !all.efficiency.enabled && !all.priority.enabled);
        assert_eq!(all.end.why.map(|t| t.to_string()).as_deref(), Some("nope"));
        let mixed = plan(&[facts(no.clone(), no.clone()), facts(None, None)], lang);
        assert!(mixed.end.enabled && mixed.efficiency.enabled && mixed.priority.enabled);
        assert!(!mixed.eco_on, "a row not in efficiency mode");
        let mut on = facts(None, None);
        on.eco = true;
        assert!(plan(&[facts(no.clone(), no), on], lang).eco_on, "refused rows do not count against the toggle");
    }

    #[test]
    fn restore_is_offered_with_the_level_this_session_found() {
        let lang = UiLang::EN;
        let mut f = facts(None, None);
        assert!(plan(std::slice::from_ref(&f), lang).restore.is_none());
        f.restore = Some(PriorityClass::BelowNormal);
        let p = plan(&[f], lang);
        let items = priority_items(&p, lang);
        match items.last() {
            Some(MenuItem::Custom { id, label, .. }) => {
                assert_eq!(*id, PRIO_RESTORE);
                assert_eq!(label.to_string(), "Restore Below normal");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_band_strings_are_all_in_italian() {
        let p = plan(&[facts(None, None)], UiLang::IT);
        let items = priority_items(&p, UiLang::IT);
        let names: Vec<String> = items
            .iter()
            .filter_map(|i| match i {
                MenuItem::Custom { label, .. } => Some(label.to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(names, ["Alta", "Superiore al normale", "Normale", "Inferiore al normale", "Bassa"]);
    }
}
