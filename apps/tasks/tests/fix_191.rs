//! Fixes of the first live test of 1.9.0: search in the default view, Esc, the Details page's commands and columns,
//! the search field's hint and the Efficiency status.

use std::path::Path;
use std::sync::Arc;

use oled_sysmon::ProcKey;
use oled_ui::geom::PointL;
use oled_ui::harness::Harness;
use oled_ui::model::ListModel;
use oled_ui::RectP;
use tasks::app::args::PreviewLang;
use tasks::app::exec::RecordingExecutor;
use tasks::app::launch::RecordingLauncher;
use tasks::ui::commands::{CLOSE_ONLY, END_ONLY};
use tasks::ui::rows::{proc_key, RowKind};
use tasks::ui::scene::{self, Scene};
use tasks::ui::screen::{InjectCommand, TasksScreen};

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

fn centre(r: RectP) -> PointL {
    PointL { x: (r.l + r.r) / 2, y: (r.t + r.b) / 2 }
}

fn select(h: &mut Harness<TasksScreen>, pid: u32) {
    let row = h.screen().table().model().row_of(proc_key(key_of(pid))).unwrap_or_else(|| panic!("no row for {pid}"));
    let at = h.screen().table().row_rect(row).expect("the row is on screen");
    h.click(centre(at));
}

fn selected(h: &Harness<TasksScreen>) -> usize {
    let t = h.screen().table();
    let mut n = 0;
    t.selection().for_each(t.model(), &mut |_, _| n += 1);
    n
}

fn closes(h: &Harness<TasksScreen>) -> bool {
    h.last_outputs().iter().any(|o| o == "CloseWindow")
}

fn process_rows(h: &Harness<TasksScreen>) -> usize {
    h.screen().table().model().rows.iter().filter(|r| matches!(r.kind, RowKind::Proc(_))).count()
}

// ---- search in the default view

#[test]
fn grouped_search_finds_every_process_by_name_publisher_or_pid() {
    // Apps and background processes sit in groups of one process: a group row, not a process row.
    for query in ["calculatorapp", "calc", "notes", "syncer", "helper", "7500", "ember", "orbit", "dwm", "7001"] {
        let mut h = open("t3a_grouped");
        h.key("Ctrl+F").type_text(query);
        let counted = h.screen().chrome().counted().map(|(n, _)| n);
        assert!(counted.is_some_and(|n| n > 0), "\"{query}\" finds nothing in the Grouped view: {counted:?}");
        assert!(process_rows(&h) > 0, "\"{query}\": no process row is shown");
    }
}

#[test]
fn grouped_search_opens_the_group_that_holds_the_match() {
    let mut h = open("t3a_grouped");
    h.key("Ctrl+F").type_text("7001");
    let m = h.screen().table().model();
    let shown: Vec<u32> = m
        .rows
        .iter()
        .filter_map(|r| match r.kind {
            RowKind::Proc(k) => Some(k.pid),
            _ => None,
        })
        .collect();
    assert_eq!(shown, vec![7001], "the one process, under its open group");
}

// ---- Esc never closes Tasks

#[test]
fn the_window_does_not_close_on_esc() {
    assert!(!tasks::app::main_spec("Tasks".into(), false).esc_closes);
}

#[test]
fn esc_clears_the_search_then_the_extra_selection_then_does_nothing() {
    let mut h = open("details_default");
    select(&mut h, 3000);
    assert_eq!(selected(&h), 1);
    h.key("Ctrl+F").type_text("pri");
    h.key("Esc");
    assert_eq!(h.screen().parts().search.query(), "", "the first Esc cleared the search");
    h.key("Esc");
    h.key("Esc");
    assert!(!closes(&h));
    // Several rows selected: Esc goes down to the focused row, then does nothing.
    h.key("Shift+Down");
    assert_eq!(selected(&h), 2);
    h.key("Esc");
    assert_eq!(selected(&h), 1, "the next Esc cleared the multi-selection");
    h.key("Esc");
    h.key("Esc");
    assert_eq!(selected(&h), 1);
    assert!(!closes(&h), "and nothing closed the window");
}

// ---- the Details page

fn run_sheet_open(h: &Harness<TasksScreen>) -> bool {
    h.a11y_dump().contains("Run new task")
}

#[test]
fn ctrl_n_opens_run_new_task_on_the_details_page_as_on_processes() {
    let mut on_processes = open("t3a_grouped");
    on_processes.key("Ctrl+N");
    assert!(run_sheet_open(&on_processes), "Processes");
    let mut h = open("details_default");
    h.key("Ctrl+N");
    assert!(run_sheet_open(&h), "Details");
}

#[test]
fn the_band_names_the_program_and_offers_close_on_the_details_page() {
    let mut h = open("details_default");
    select(&mut h, 3000);
    let bar = h.screen().parts().band.bar().expect("the band");
    let close = bar.item(CLOSE_ONLY).expect("Close");
    assert!(close.enabled, "Close is on for a process with a window that responds");
    let tip = bar.description_of(CLOSE_ONLY).map(|t| t.to_string()).unwrap_or_default();
    assert!(tip.starts_with("Closes the window of Prism"), "named by its program: {tip}");
    assert!(bar.item(END_ONLY).is_some_and(|i| i.enabled));
    // A process with no window of its own keeps Close off.
    select(&mut h, 2010);
    let bar = h.screen().parts().band.bar().expect("the band");
    assert!(!bar.item(CLOSE_ONLY).expect("Close").enabled);
    // A process that does not respond keeps it off as well, as on Processes.
    select(&mut h, 7000);
    let bar = h.screen().parts().band.bar().expect("the band");
    assert!(!bar.item(CLOSE_ONLY).expect("Close").enabled);
}

#[test]
fn the_details_row_carries_the_name_of_its_program() {
    let h = open("details_default");
    let m = h.screen().table().model();
    let row = m.row_of(proc_key(key_of(3000))).expect("the row");
    assert_eq!(m.name(row), "Prism");
}

// ---- a column added from the chooser

fn logical_width(h: &Harness<TasksScreen>) -> i32 {
    h.screen().table().viewport().w()
}

fn shown_width(h: &Harness<TasksScreen>) -> i32 {
    let floor = oled_ui::tokens::COL_MIN_W;
    h.screen().table().columns().iter().filter(|c| c.visible).map(|c| c.width.max(c.min.max(floor))).sum()
}

#[test]
fn the_columns_fit_the_list_when_the_chooser_adds_some() {
    use tasks::ui::details::toggle_command;
    let mut h = open("details_default");
    assert!(shown_width(&h) <= logical_width(&h), "the default columns fit");
    // Priority, Command line and Path are optional and wide: 110 + 320 + 280 more.
    for i in [7, 11, 12] {
        h.send(Box::new(InjectCommand(toggle_command(i))));
        h.render();
        assert!(
            shown_width(&h) <= logical_width(&h),
            "after column {i}: the columns are {} px wide in a list of {} px",
            shown_width(&h),
            logical_width(&h)
        );
    }
}

// ---- the head

#[test]
fn the_search_hint_is_short_enough_for_the_field() {
    use tasks::strings::{k, t};
    for lang in [oled_ui::UiLang::EN, oled_ui::UiLang::IT] {
        let hint = t(lang, k::TASKS_SEARCH_PLACEHOLDER);
        assert!(hint.chars().count() <= 16, "{hint}: the field shows about 17 characters beside its key");
    }
}

/// Writes the scenes this fix changed to PNG files when DOCK_SHOTS_DIR is set (for looking at them); nothing otherwise.
#[test]
fn write_pictures_for_looking() {
    let Some(dir) = std::env::var_os("DOCK_SHOTS_DIR") else { return };
    let dir = std::path::PathBuf::from(dir);
    let _ = std::fs::create_dir_all(&dir);
    let at = |name: &str, dpi: u32| {
        let launcher = Arc::new(RecordingLauncher::default());
        let exec = Arc::new(RecordingExecutor::default());
        scene::open(&load(name), PreviewLang::It, dpi, launcher, exec).unwrap_or_else(|e| panic!("{e}"))
    };
    let mut h = at("t3a_grouped", 120);
    h.key("Ctrl+F").type_text("calc");
    h.render().write_png(&dir.join("grouped-search.png")).unwrap();
    let mut h = at("details_default", 120);
    select(&mut h, 3000);
    h.render().write_png(&dir.join("details-band.png")).unwrap();
    for i in [7, 11, 12] {
        h.send(Box::new(InjectCommand(tasks::ui::details::toggle_command(i))));
    }
    h.render().write_png(&dir.join("details-columns.png")).unwrap();
    let mut h = at("details_default", 120);
    h.key("Ctrl+N");
    h.render().write_png(&dir.join("details-run.png")).unwrap();
}
