//! Every command: its id, its label (a key), its chord and the module that handles it. Chords of later slices
//! (Ctrl+Shift+A, Ctrl+,, Ctrl+E, Ctrl+O) are not bound; Ctrl+W, Alt+F4 and Esc are the kit's, and Ctrl+Tab is
//! taken in keys.rs.

use oled_ui::verbs::Verb;
// Through an alias: tests/workspace.rs reads the plain "Command" + "::new(" as a process spawn.
use oled_ui::Command as Cmd;
use oled_ui::{Chord, CommandId, CommandTable, EventCx, Key, Mods, UiLang};

use super::screen::TasksScreen;
use super::{
    about, actions, band, chrome, details, grouped, keysheet, more_menu, perf, rows, run, search, strip, view,
};
use crate::app::updated;
use crate::strings::{k, t};

pub const PAGE_PROCESSES: CommandId = CommandId(1);
pub const FIND: CommandId = CommandId(2);
pub const SAMPLE_NOW: CommandId = CommandId(3);
pub const PAUSE: CommandId = CommandId(4);
pub const DENSITY_STANDARD: CommandId = CommandId(5);
pub const DENSITY_COMPACT: CommandId = CommandId(6);
pub const MORE: CommandId = CommandId(7);
pub const KEYS: CommandId = CommandId(8);
pub const VIEW_GROUPED: CommandId = CommandId(9);
pub const VIEW_TREE: CommandId = CommandId(10);
pub const VIEW_LIST: CommandId = CommandId(11);
pub const SORT_COL_1: CommandId = CommandId(12);
pub const SORT_COL_2: CommandId = CommandId(13);
pub const SORT_COL_3: CommandId = CommandId(14);
pub const SORT_COL_4: CommandId = CommandId(15);
/// Verb Close or End, by row.
pub const CLOSE_OR_END: CommandId = CommandId(16);
pub const END_NOW: CommandId = CommandId(17);
pub const END_TREE: CommandId = CommandId(18);
pub const REOPEN: CommandId = CommandId(19);
pub const OPEN_WINDOWS_TM: CommandId = CommandId(20);
pub const REFRESH_HALF: CommandId = CommandId(21);
pub const REFRESH_ONE: CommandId = CommandId(22);
pub const REFRESH_TWO: CommandId = CommandId(23);
pub const REFRESH_FIVE: CommandId = CommandId(24);
pub const REFRESH_PAUSED: CommandId = CommandId(25);
pub const ALWAYS_ON_TOP: CommandId = CommandId(26);
pub const OPEN_SORTED_AUTO: CommandId = CommandId(27);
pub const OPEN_SORTED_CPU: CommandId = CommandId(28);
pub const OPEN_SORTED_MEMORY: CommandId = CommandId(29);
pub const ABOUT: CommandId = CommandId(30);
pub const RESTART_TO_UPDATE: CommandId = CommandId(31);
pub const PAGE_PERFORMANCE: CommandId = CommandId(32);
pub const PAGE_DETAILS: CommandId = CommandId(33);
pub const RAIL_TOGGLE: CommandId = CommandId(34);
pub const STRIP_AUTO: CommandId = CommandId(35);
pub const STRIP_LINE: CommandId = CommandId(36);
pub const STRIP_OFF: CommandId = CommandId(37);
pub const ACCENT_COLOUR: CommandId = CommandId(38);
/// Close alone (the band's Chiudi): the windows of an Apps group, never an End.
pub const CLOSE_ONLY: CommandId = CommandId(39);
/// End alone (the band's Termina): ends the processes whatever the row's verb.
pub const END_ONLY: CommandId = CommandId(40);
pub const EFFICIENCY: CommandId = CommandId(41);
pub const PRIO_HIGH: CommandId = CommandId(42);
pub const PRIO_ABOVE: CommandId = CommandId(43);
pub const PRIO_NORMAL: CommandId = CommandId(44);
pub const PRIO_BELOW: CommandId = CommandId(45);
pub const PRIO_LOW: CommandId = CommandId(46);
/// Puts back the level this session changed.
pub const PRIO_RESTORE: CommandId = CommandId(47);
pub const OPEN_PATH: CommandId = CommandId(48);
pub const PROPERTIES: CommandId = CommandId(49);
pub const SEARCH_ONLINE: CommandId = CommandId(50);
pub const COPY_PATH: CommandId = CommandId(51);
pub const RESTART_EXPLORER: CommandId = CommandId(52);
pub const GO_DETAILS: CommandId = CommandId(53);
pub const EXPAND_ROW: CommandId = CommandId(54);
pub const COLLAPSE_ROW: CommandId = CommandId(55);
/// The band's Priority menu button (its menu holds the PRIO_ commands).
pub const BAND_PRIORITY: CommandId = CommandId(56);
/// The band's "Columns..." on the Details page (the chooser's own entries are details::toggle_command).
pub const COLUMNS: CommandId = CommandId(57);
/// The Performance page's "Copy data": its figures and facts as text (Ctrl+C on that page; the screen takes the chord).
pub const COPY_PERF_DATA: CommandId = CommandId(58);

/// Run new task: opens its dialog (the head's button and Ctrl+N on Processes).
pub const RUN_NEW: CommandId = CommandId(59);

/// Every id, in table order.
pub const ALL: [CommandId; 59] = [
    PAGE_PROCESSES,
    FIND,
    SAMPLE_NOW,
    PAUSE,
    DENSITY_STANDARD,
    DENSITY_COMPACT,
    MORE,
    KEYS,
    VIEW_GROUPED,
    VIEW_TREE,
    VIEW_LIST,
    SORT_COL_1,
    SORT_COL_2,
    SORT_COL_3,
    SORT_COL_4,
    CLOSE_OR_END,
    END_NOW,
    END_TREE,
    REOPEN,
    OPEN_WINDOWS_TM,
    REFRESH_HALF,
    REFRESH_ONE,
    REFRESH_TWO,
    REFRESH_FIVE,
    REFRESH_PAUSED,
    ALWAYS_ON_TOP,
    OPEN_SORTED_AUTO,
    OPEN_SORTED_CPU,
    OPEN_SORTED_MEMORY,
    ABOUT,
    RESTART_TO_UPDATE,
    PAGE_PERFORMANCE,
    PAGE_DETAILS,
    RAIL_TOGGLE,
    STRIP_AUTO,
    STRIP_LINE,
    STRIP_OFF,
    ACCENT_COLOUR,
    CLOSE_ONLY,
    END_ONLY,
    EFFICIENCY,
    PRIO_HIGH,
    PRIO_ABOVE,
    PRIO_NORMAL,
    PRIO_BELOW,
    PRIO_LOW,
    PRIO_RESTORE,
    OPEN_PATH,
    PROPERTIES,
    SEARCH_ONLINE,
    COPY_PATH,
    RESTART_EXPLORER,
    GO_DETAILS,
    EXPAND_ROW,
    COLLAPSE_ROW,
    BAND_PRIORITY,
    COLUMNS,
    COPY_PERF_DATA,
    RUN_NEW,
];

/// VK_PAUSE (not a name Chord::parse reads).
const KEY_PAUSE: Key = Key(0x13);

fn chord(s: &str) -> Option<Chord> {
    Chord::parse(s)
}

/// The table of the window, labels in `lang`. Err names the command the kit refused or whose chord does not parse.
pub fn table(lang: UiLang) -> Result<CommandTable, String> {
    let l = |key| t(lang, key);
    let sort_col = |n: u8| {
        let text = oled_sys::i18n::subst(&t(lang, k::TASKS_CMD_SORT_COL), &[("n", &n.to_string())]);
        Cmd::new(
            match n {
                1 => SORT_COL_1,
                2 => SORT_COL_2,
                3 => SORT_COL_3,
                _ => SORT_COL_4,
            },
            text.into(),
        )
    };
    // A chord string Chord::parse cannot read fails the table instead of leaving the command without its key.
    let with = |c: Cmd, s: &str| {
        let id = c.id;
        chord(s).map(|ch| c.chord(ch)).ok_or_else(|| format!("command {}: chord {s:?}", id.0))
    };
    let alt = |c: Cmd, s: &str| {
        let id = c.id;
        chord(s).map(|ch| c.alt_chord(ch)).ok_or_else(|| format!("command {}: alt chord {s:?}", id.0))
    };
    let list = [
        with(Cmd::new(PAGE_PROCESSES, l(k::TASKS_TAB_PROCESSES)), "Ctrl+1")?,
        with(Cmd::new(FIND, l(k::TASKS_SEARCH_LABEL)), "Ctrl+F")?,
        with(Cmd::new(SAMPLE_NOW, l(k::TASKS_CMD_SAMPLE_NOW)), "F5")?,
        with(Cmd::new(PAUSE, l(k::TASKS_MORE_PAUSED)), "Ctrl+P")?.alt_chord(Chord::new(Mods::NONE, KEY_PAUSE)),
        with(Cmd::new(DENSITY_STANDARD, l(k::TASKS_MORE_STANDARD)), "Ctrl+=")?,
        with(Cmd::new(DENSITY_COMPACT, l(k::TASKS_MORE_COMPACT)), "Ctrl+-")?,
        alt(with(Cmd::new(MORE, l(k::TASKS_RAIL_SETTINGS)), "F10")?, "Alt+M")?,
        with(Cmd::new(KEYS, l(k::TASKS_MORE_KEYS)), "F1")?,
        with(Cmd::new(VIEW_GROUPED, l(k::TASKS_VIEW_GROUPED)), "Ctrl+G")?,
        with(Cmd::new(VIEW_TREE, l(k::TASKS_VIEW_TREE)), "Ctrl+T")?,
        with(Cmd::new(VIEW_LIST, l(k::TASKS_VIEW_LIST)), "Ctrl+L")?,
        with(sort_col(1), "Ctrl+Shift+1")?,
        with(sort_col(2), "Ctrl+Shift+2")?,
        with(sort_col(3), "Ctrl+Shift+3")?,
        with(sort_col(4), "Ctrl+Shift+4")?,
        with(Verb::Close.command(CLOSE_OR_END, lang), "Del")?,
        with(Verb::EndNow.command(END_NOW, lang), "Shift+Del")?,
        Cmd::new(END_TREE, l(k::TASKS_VERB_END_TREE)),
        Cmd::new(REOPEN, l(k::TASKS_ROW_REOPEN)),
        Cmd::new(OPEN_WINDOWS_TM, l(k::TASKS_MORE_WINDOWS_TM)).description(l(k::TASKS_MORE_WINDOWS_TM_DESC)),
        Cmd::new(REFRESH_HALF, l(k::TASKS_REFRESH_HALF)),
        Cmd::new(REFRESH_ONE, l(k::TASKS_REFRESH_ONE)),
        Cmd::new(REFRESH_TWO, l(k::TASKS_REFRESH_TWO)),
        Cmd::new(REFRESH_FIVE, l(k::TASKS_REFRESH_FIVE)),
        Cmd::new(REFRESH_PAUSED, l(k::TASKS_MORE_PAUSED)),
        Cmd::new(ALWAYS_ON_TOP, l(k::TASKS_MORE_ON_TOP)),
        Cmd::new(OPEN_SORTED_AUTO, l(k::TASKS_MORE_AUTO)),
        Cmd::new(OPEN_SORTED_CPU, l(k::TASKS_COL_CPU)),
        Cmd::new(OPEN_SORTED_MEMORY, l(k::TASKS_COL_MEMORY)),
        Cmd::new(
            ABOUT,
            oled_sys::i18n::subst(&l(k::TASKS_MORE_ABOUT), &[("name", crate::strings::app_name(lang).as_ref())]).into(),
        ),
        Cmd::new(RESTART_TO_UPDATE, l(k::TASKS_UPDATED_ACTION)),
        with(Cmd::new(PAGE_PERFORMANCE, l(k::TASKS_TAB_PERFORMANCE)), "Ctrl+2")?,
        with(Cmd::new(PAGE_DETAILS, l(k::TASKS_TAB_DETAILS)), "Ctrl+3")?,
        with(Cmd::new(RAIL_TOGGLE, l(k::TASKS_RAIL_COLLAPSE)), "Ctrl+B")?,
        Cmd::new(STRIP_AUTO, l(k::TASKS_SETTINGS_STRIP_AUTO)),
        Cmd::new(STRIP_LINE, l(k::TASKS_SETTINGS_STRIP_LINE)),
        Cmd::new(STRIP_OFF, l(k::TASKS_SETTINGS_STRIP_OFF)),
        Cmd::new(ACCENT_COLOUR, l(k::TASKS_SETTINGS_ACCENT)),
        Cmd::new(CLOSE_ONLY, l(k::TASKS_BAND_CLOSE_PLAIN)),
        Cmd::new(END_ONLY, l(k::TASKS_BAND_END)),
        Cmd::new(EFFICIENCY, l(k::TASKS_BAND_EFFICIENCY)),
        Cmd::new(PRIO_HIGH, l(k::TASKS_BAND_LEVEL_HIGH)),
        Cmd::new(PRIO_ABOVE, l(k::TASKS_BAND_LEVEL_ABOVE)),
        Cmd::new(PRIO_NORMAL, l(k::TASKS_BAND_LEVEL_NORMAL)),
        Cmd::new(PRIO_BELOW, l(k::TASKS_BAND_LEVEL_BELOW)),
        Cmd::new(PRIO_LOW, l(k::TASKS_BAND_LEVEL_LOW)),
        Cmd::new(PRIO_RESTORE, l(k::TASKS_BAND_RESTORE_PLAIN)),
        Cmd::new(OPEN_PATH, l(k::TASKS_BAND_OPEN_PATH)),
        Cmd::new(PROPERTIES, l(k::TASKS_BAND_PROPERTIES)),
        Cmd::new(SEARCH_ONLINE, l(k::TASKS_BAND_SEARCH_ONLINE)),
        Cmd::new(COPY_PATH, l(k::TASKS_BAND_COPY_PATH)),
        Cmd::new(RESTART_EXPLORER, l(k::TASKS_BAND_RESTART_EXPLORER)),
        Cmd::new(GO_DETAILS, l(k::TASKS_BAND_GO_DETAILS)),
        Cmd::new(EXPAND_ROW, l(k::TASKS_BAND_EXPAND)),
        Cmd::new(COLLAPSE_ROW, l(k::TASKS_BAND_COLLAPSE)),
        Cmd::new(BAND_PRIORITY, l(k::TASKS_BAND_PRIORITY_PLAIN)),
        Cmd::new(COLUMNS, l(k::TASKS_BAND_COLUMNS)),
        Cmd::new(COPY_PERF_DATA, l(k::TASKS_PERF_COPY)),
        with(Cmd::new(RUN_NEW, l(k::TASKS_RUN_TITLE)), "Ctrl+N")?,
    ];
    let mut table = CommandTable::new();
    for c in list {
        let id = c.id;
        table.add(c).map_err(|e| format!("command {}: {e}", id.0))?;
    }
    Ok(table)
}

/// SORT_COL_1 .. SORT_COL_4: sorts by the nth visible column.
fn sort_by_column(s: &mut TasksScreen, cx: &mut EventCx, id: CommandId) {
    let n = match id {
        SORT_COL_1 => 0,
        SORT_COL_2 => 1,
        SORT_COL_3 => 2,
        SORT_COL_4 => 3,
        _ => return,
    };
    let Some(col) = s
        .table
        .columns()
        .iter()
        .filter(|c| c.visible && c.id != rows::COL_STATUS)
        .nth(n)
        .and_then(|c| rows::column_of(c.id))
    else {
        return;
    };
    s.v.set_sort(col);
    let now = cx.now_ms();
    s.run_pipeline(cx, now);
}

/// Event::Command(id): the handler of the module that owns it.
pub fn dispatch(s: &mut TasksScreen, cx: &mut EventCx, id: CommandId) {
    match id {
        PAGE_PROCESSES | PAGE_DETAILS => details::on_page_command(s, cx, id),
        PAGE_PERFORMANCE | MORE | RAIL_TOGGLE => chrome::on_command(s, cx, id),
        COLUMNS => details::on_command(s, cx, id),
        COPY_PERF_DATA => perf::on_command(s, cx, id),
        RUN_NEW => run::on_command(s, cx, id),
        _ if details::toggle_index(id).is_some() => details::on_command(s, cx, id),
        // The Performance page has no search field to take the focus.
        FIND if s.chrome.page() == crate::model::view::Page::Performance => {}
        FIND => search::on_command(s, cx, id),
        SAMPLE_NOW | PAUSE => view::on_command(s, cx, id),
        DENSITY_STANDARD | DENSITY_COMPACT | OPEN_WINDOWS_TM | REFRESH_HALF | REFRESH_ONE | REFRESH_TWO
        | REFRESH_FIVE | REFRESH_PAUSED | ALWAYS_ON_TOP | OPEN_SORTED_AUTO | OPEN_SORTED_CPU | OPEN_SORTED_MEMORY
        | ACCENT_COLOUR => more_menu::on_command(s, cx, id),
        STRIP_AUTO | STRIP_LINE | STRIP_OFF => {
            more_menu::on_command(s, cx, id);
            strip::on_option(s, cx);
        }
        KEYS => keysheet::on_command(s, cx, id),
        VIEW_GROUPED | VIEW_TREE | VIEW_LIST => grouped::on_command(s, cx, id),
        SORT_COL_1 | SORT_COL_2 | SORT_COL_3 | SORT_COL_4 => sort_by_column(s, cx, id),
        CLOSE_OR_END | END_NOW | END_TREE | REOPEN | CLOSE_ONLY | END_ONLY => actions::on_command(s, cx, id),
        EFFICIENCY | PRIO_HIGH | PRIO_ABOVE | PRIO_NORMAL | PRIO_BELOW | PRIO_LOW | PRIO_RESTORE | OPEN_PATH
        | PROPERTIES | SEARCH_ONLINE | COPY_PATH | RESTART_EXPLORER | GO_DETAILS | EXPAND_ROW | COLLAPSE_ROW
        | BAND_PRIORITY => band::on_command(s, cx, id),
        ABOUT => about::on_command(s, cx, id),
        RESTART_TO_UPDATE => updated::on_command(s, cx, id),
        _ => {}
    }
}