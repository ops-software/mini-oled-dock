//! The Details page: its columns and the chooser, the facts the rows show (user, command line, priority, efficiency),
//! the hand-over from Processes, the roles of an app's members, what the reader is asked and the goldens of its states
//! (the CI runner's base set, or the local one for looking).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use oled_sysmon::ProcKey;
use oled_ui::geom::PointL;
use oled_ui::harness::{golden, Harness};
use oled_ui::model::{CellOut, ListModel, RowKey, Selection, TableModel};
use oled_ui::theme::Tokens;
use tasks::app::args::PreviewLang;
use tasks::app::exec::RecordingExecutor;
use tasks::app::launch::RecordingLauncher;
use tasks::app::options::ColumnPref;
use tasks::app::procinfo::{self, spawn_with, Answer, Backend, Job};
use tasks::model::view::{Page, ViewMode};
use tasks::ui::band::{self, Level};
use tasks::ui::commands::{COLUMNS, GO_DETAILS, PAGE_DETAILS, PAGE_PROCESSES, VIEW_LIST};
use tasks::ui::details;
use tasks::ui::rows::{proc_key, COL_COMMAND_LINE, COL_IMAGE, COL_NAME, COL_PATH, COL_PID, COL_STATUS, COL_USER};
use tasks::ui::scene::{self, Scene};
use tasks::ui::screen::{InjectCommand, TasksScreen};

const SCENES: [&str; 10] = [
    "details_default",
    "details_hidden_shown",
    "details_chooser",
    "details_columns_menu",
    "details_cmdline_tip",
    "details_unknown_user",
    "details_landing",
    "details_loading",
    "details_no_match",
    "rows_roles",
];

fn load(name: &str) -> Scene {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes").join(format!("{name}.json"));
    Scene::load(&path).unwrap_or_else(|e| panic!("{e}"))
}

fn open(name: &str) -> Harness<TasksScreen> {
    let launcher = Arc::new(RecordingLauncher::default());
    let exec = Arc::new(RecordingExecutor::default());
    scene::open(&load(name), PreviewLang::En, 96, launcher, exec).unwrap_or_else(|e| panic!("{e}"))
}

fn key_of(pid: u32) -> ProcKey {
    ProcKey { pid, created: 133_500_000_000_000_000 + u64::from(pid) * 1000 }
}

fn row_of(h: &Harness<TasksScreen>, pid: u32) -> usize {
    h.screen().table().model().row_of(proc_key(key_of(pid))).unwrap_or_else(|| panic!("no row for pid {pid}"))
}

fn cell(h: &Harness<TasksScreen>, pid: u32, col: oled_ui::model::ColId) -> CellOut {
    let mut out = CellOut::default();
    h.screen().table().model().cell(row_of(h, pid), col, &mut out);
    out
}

fn ids(h: &Harness<TasksScreen>) -> Vec<(u16, bool)> {
    h.screen().table().columns().iter().map(|c| (c.id.0, c.visible)).collect()
}

// ---- the goldens

fn matrix() -> Vec<(PreviewLang, u32)> {
    let mut v = Vec::new();
    for lang in [PreviewLang::En, PreviewLang::It] {
        for dpi in [96, 120, 144, 192] {
            v.push((lang, dpi));
        }
    }
    v.push((PreviewLang::Pseudo, 144));
    v
}

#[test]
fn golden_every_scene_matches() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden");
    let diff = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("golden").join("tasks");
    for name in SCENES {
        let scene = load(name);
        for (lang, dpi) in matrix() {
            let launcher = Arc::new(RecordingLauncher::default());
            let exec = Arc::new(RecordingExecutor::default());
            let mut h = scene::open_with(&scene, lang, dpi, Tokens::oled(), launcher, exec)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            h.assert_named();
            let cell = match lang {
                PreviewLang::En => "en",
                PreviewLang::It => "it",
                PreviewLang::Pseudo => "pseudo",
            };
            golden::check(&root, &diff, &format!("{name}/{cell}-{dpi}"), &h.render());
            if lang == PreviewLang::En && dpi == 96 {
                golden::check_text(&root, &diff, &format!("{name}/a11y.txt"), &h.a11y_dump());
            }
        }
    }
}

// ---- the page

#[test]
fn the_page_is_a_flat_list_with_the_designed_columns() {
    let h = open("details_default");
    assert_eq!(h.screen().chrome().page(), Page::Details);
    assert_eq!(h.screen().view().mode(), ViewMode::List, "one flat list");
    let want: Vec<(u16, bool)> = vec![
        (COL_NAME.0, true),
        (COL_PID.0, true),
        (COL_STATUS.0, true),
        (COL_USER.0, true),
        (1, true),
        (2, true),
        (COL_IMAGE.0, true),
        (8, false),
        (9, false),
        (10, false),
        (11, false),
        (COL_COMMAND_LINE.0, false),
        (COL_PATH.0, false),
    ];
    assert_eq!(ids(&h), want);
    let widths: Vec<i32> = h.screen().table().columns().iter().filter(|c| c.visible).map(|c| c.width).collect();
    assert_eq!(widths, [200, 72, 124, 140, 80, 100, 160]);
    let model = h.screen().table().model();
    assert_eq!(model.len(), 15, "every process, no section, no group");
    assert!((0..model.len()).all(|i| model.rows[i].depth == 0 && !model.rows[i].expandable));
    assert!(h.screen().parts().band.bar().is_some(), "the band is there");
}

#[test]
fn a_row_shows_what_the_reader_told() {
    let h = open("details_default");
    let t = |pid, col| cell(&h, pid, col).text;
    assert_eq!(t(2000, COL_USER), "Mara");
    assert_eq!(t(5000, COL_USER), "SERVIZIO LOCALE");
    assert_eq!(t(4, COL_USER), "SYSTEM");
    assert_eq!(t(9000, COL_USER), "\u{2014}", "refused by Windows: a dash");
    assert_eq!(t(2000, COL_IMAGE), "ember.exe", "the image name shows on this page");
    assert_eq!(t(2000, COL_PID), "2000");
    assert_eq!(t(6000, COL_STATUS), "Efficiency");
    assert_eq!(t(7000, COL_STATUS), "Not responding");
    assert_eq!(t(2000, COL_STATUS), "");
    assert_eq!(t(2010, COL_NAME), "Ember", "the row's name is the program's, the file is the Image column");
}

#[test]
fn a_column_before_its_answer_stays_empty() {
    let h = open("details_loading");
    assert_eq!(cell(&h, 2000, COL_USER).text, "", "not answered yet: empty, no dash");
    assert_eq!(cell(&h, 2000, COL_IMAGE).text, "ember.exe", "the sample's own facts are there at once");
}

#[test]
fn the_command_line_is_cut_in_the_middle_and_whole_in_its_tip() {
    let h = open("details_cmdline_tip");
    let c = cell(&h, 8000, COL_COMMAND_LINE);
    assert!(c.text.contains("--retry=5"), "the whole text goes to the cell, the kit cuts it");
    assert_eq!(c.trim, oled_ui::text::Trim::Middle { tail: 24 });
    let tip = h.screen().table().model().row_tip(row_of(&h, 8000)).map(|t| t.to_string());
    assert_eq!(tip.as_deref(), Some(c.text.as_str()), "the row's tooltip is the full text");
    let hidden = open("details_default");
    assert_eq!(
        hidden.screen().table().model().row_tip(row_of(&hidden, 8000)),
        None,
        "no tip while the column is hidden"
    );
}

#[test]
fn the_page_has_its_own_search() {
    let mut h = open("details_default");
    h.key("Ctrl+F");
    h.type_text("ember");
    let model = h.screen().table().model();
    assert_eq!(model.len(), 5, "the five processes of the program");
    assert!(h.screen().chrome().counted().is_some_and(|(n, total)| n == 5 && total == 15));
}

// ---- the chooser and the saved columns

#[test]
fn the_chooser_shows_and_saves_a_column() {
    let mut h = open("details_default");
    h.send(Box::new(InjectCommand(details::toggle_command(7))));
    assert!(ids(&h).contains(&(8, true)), "Priority is shown now");
    let saved = h.screen().deps().options.get().details_columns.clone();
    assert_eq!(saved.len(), 13, "every column is saved, in order");
    assert!(saved.iter().any(|c| c.id == "priority" && c.visible));
    assert_eq!(saved[0], ColumnPref { id: "name".into(), width: 200, visible: true });
    // Hidden again: saved again.
    h.send(Box::new(InjectCommand(details::toggle_command(7))));
    assert!(h.screen().deps().options.get().details_columns.iter().any(|c| c.id == "priority" && !c.visible));
}

#[test]
fn the_name_cannot_be_hidden_and_has_no_entry() {
    let mut h = open("details_default");
    h.send(Box::new(InjectCommand(details::toggle_command(0))));
    assert!(ids(&h).contains(&(COL_NAME.0, true)));
    assert!(h.screen().deps().options.get().details_columns.is_empty(), "nothing was saved");
}

#[test]
fn the_saved_columns_come_back_in_their_order() {
    let mut scene = load("details_default");
    scene.details_columns = vec![
        ColumnPref { id: "path".into(), width: 333, visible: true },
        ColumnPref { id: "no-such-column".into(), width: 10, visible: true },
        ColumnPref { id: "name".into(), width: 200, visible: true },
    ];
    let h = scene::open(
        &scene,
        PreviewLang::En,
        96,
        Arc::new(RecordingLauncher::default()),
        Arc::new(RecordingExecutor::default()),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let cols = h.screen().table().columns();
    // The saved width is the most it gets: the list narrows it when the shown columns would not fit.
    assert_eq!((cols[0].id, cols[0].visible), (COL_PATH, true));
    assert!((100..=333).contains(&cols[0].width), "{}", cols[0].width);
    assert_eq!(cols[1].id, COL_NAME);
    assert_eq!(cols.len(), 13);
}

#[test]
fn the_header_menu_offers_the_columns() {
    let h = open("details_chooser");
    let menu = h.menus().last().expect("the header menu is open");
    let has_columns =
        menu.items.iter().any(|m| matches!(m, oled_ui::MenuItem::Submenu { items, .. } if items.len() == 12));
    assert!(has_columns, "a Columns entry with every column but the name");
}

#[test]
fn the_band_opens_the_chooser_on_this_page_only() {
    let mut h = open("details_default");
    h.send(Box::new(InjectCommand(COLUMNS)));
    assert!(!h.menus().is_empty(), "the chooser is a menu");
    h.key("Esc");
    let mut p = open("t3a_grouped");
    p.send(Box::new(InjectCommand(COLUMNS)));
    assert!(p.menus().is_empty(), "Processes has no chooser");
}

// ---- the hand-over

fn selected(h: &Harness<TasksScreen>) -> Vec<RowKey> {
    match h.screen().table().selection() {
        Selection::Single(k) => vec![*k],
        _ => Vec::new(),
    }
}

#[test]
fn go_to_details_selects_the_process_in_view() {
    let h = open("details_landing");
    assert_eq!(h.screen().chrome().page(), Page::Details);
    assert_eq!(selected(&h), vec![proc_key(key_of(7000))]);
    assert!(h.screen().table().visible_rows().contains(&row_of(&h, 7000)), "far down the list, and brought into view");
}

#[test]
fn an_app_goes_to_its_main_process() {
    let mut h = open("rows_roles");
    h.send(Box::new(InjectCommand(GO_DETAILS)));
    assert_eq!(h.screen().chrome().page(), Page::Details);
    assert_eq!(selected(&h), vec![proc_key(key_of(2000))], "the member that owns the window");
}

#[test]
fn going_back_restores_the_processes_view_and_sort() {
    let mut h = open("details_landing");
    h.send(Box::new(InjectCommand(VIEW_LIST)));
    assert_eq!(h.screen().view().mode(), ViewMode::List, "the view keys do nothing on Details");
    h.send(Box::new(InjectCommand(PAGE_PROCESSES)));
    assert_eq!(h.screen().view().mode(), ViewMode::Grouped);
    assert_eq!(h.screen().chrome().page(), Page::Processes);
    let cols: Vec<_> = h.screen().table().columns().iter().filter(|c| c.visible).map(|c| c.id.0).collect();
    assert_eq!(cols, [0, 5, 1, 2, 3], "Processes has its own columns again");
    h.send(Box::new(InjectCommand(PAGE_DETAILS)));
    assert_eq!(h.screen().table().columns().iter().filter(|c| c.visible).count(), 7);
}

#[test]
fn the_go_to_command_is_refused_on_the_page_itself() {
    let mut h = open("details_default");
    h.send(Box::new(InjectCommand(GO_DETAILS)));
    assert_eq!(h.screen().chrome().page(), Page::Details);
}

// ---- the roles

#[test]
fn members_carry_their_role_and_only_from_a_type_switch() {
    let mut h = open("rows_roles");
    let name = |h: &Harness<TasksScreen>, pid| h.screen().table().model().name(row_of(h, pid)).to_string();
    assert_eq!(name(&h, 2010), "Ember  GPU process");
    assert_eq!(name(&h, 2020), "Ember  web pages");
    assert_eq!(name(&h, 2030), "Ember  service");
    assert_eq!(name(&h, 2040), "Ember  error reporting");
    h.send(Box::new(InjectCommand(PAGE_DETAILS)));
    assert_eq!(name(&h, 2010), "Ember", "the Details page names the program only");
}

// ---- what the reader is asked

#[test]
fn only_the_rows_on_screen_are_asked() {
    let h = open("details_default");
    let model = h.screen().table().model();
    let window = h.screen().table().visible_rows();
    let keys = details::visible_keys(model, window.clone());
    assert!(keys.len() <= window.len());
    assert!(keys.iter().all(|k| k.pid != 0), "never the idle process");
    let none = details::visible_keys(model, 3..3);
    assert!(none.is_empty());
    let first_two = details::visible_keys(model, 0..2);
    assert!(first_two.len() <= 2);
    assert_eq!(details::visible_keys(model, 0..10_000).len(), 14, "a window past the end is cut");
}

/// A reader that answers every key "refused" and remembers which keys it was asked for.
struct Recorder(Arc<Mutex<Vec<ProcKey>>>);

impl Backend for Recorder {
    fn read(&mut self, job: Job) -> Answer {
        self.0.lock().unwrap().push(job.key);
        Answer::Denied(job.key)
    }
}

#[test]
fn the_reader_is_asked_for_the_rows_on_screen_only() {
    let mut scene = load("details_default");
    scene.size = [1120, 300];
    scene.facts.clear();
    let mut h = scene::open(
        &scene,
        PreviewLang::En,
        96,
        Arc::new(RecordingLauncher::default()),
        Arc::new(RecordingExecutor::default()),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let log = Arc::new(Mutex::new(Vec::new()));
    let reader = spawn_with(
        {
            let log = Arc::clone(&log);
            move || Recorder(log)
        },
        || {},
    )
    .expect("the reader's thread");
    h.send(Box::new(procinfo::Started(reader)));
    for _ in 0..100 {
        if !log.lock().unwrap().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(100));
    let asked = log.lock().unwrap().clone();
    let shown = details::visible_keys(h.screen().table().model(), h.screen().table().visible_rows());
    assert!(!asked.is_empty(), "the rows on screen were asked");
    assert!(asked.iter().all(|k| shown.contains(k)), "and no other row");
    assert!(asked.len() < 14, "the list is longer than the window");
    assert!(asked.iter().all(|k| k.pid != 0), "never the idle process");
}

// ---- the band reads the reader's word

#[test]
fn the_band_prefers_the_readers_levels_to_the_snapshot() {
    let mut h = open("details_default");
    // The snapshot says Normal for this process; the reader (a fresher read) says it is Above normal.
    let keys = [proc_key(key_of(3000))];
    assert_eq!(h.screen().view().procs().find(key_of(3000)).map(|p| p.base_prio), Some(8));
    let rows = band::gather(h.screen_mut(), &keys, oled_ui::UiLang::EN);
    assert_eq!(rows[0].level, Some(Level::Set(tasks::app::exec::tune::PriorityClass::AboveNormal)));
    let rows = band::gather(h.screen_mut(), &[proc_key(key_of(8000))], oled_ui::UiLang::EN);
    assert_eq!(
        rows[0].level,
        Some(Level::Set(tasks::app::exec::tune::PriorityClass::High)),
        "the reader's class is High as well: both agree"
    );
    let rows = band::gather(h.screen_mut(), &[proc_key(key_of(6000))], oled_ui::UiLang::EN);
    assert!(rows[0].eco, "the reader says efficiency mode is on");
    let rows = band::gather(h.screen_mut(), &[proc_key(key_of(2000))], oled_ui::UiLang::EN);
    assert!(!rows[0].eco);
}

fn _unused(_: PointL) {}
