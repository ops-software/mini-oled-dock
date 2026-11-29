//! Run new task's goldens and checks: the head's button, the sheet with its drop-down, what OK and Enter do and what they
//! never do (the launcher only records here: nothing is started).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use oled_ui::harness::{golden, Harness};
use oled_ui::theme::Tokens;
use oled_ui::{PointL, RectP};
use tasks::app::args::PreviewLang;
use tasks::app::exec::RecordingExecutor;
use tasks::app::launch::{BrowseDone, LaunchReq, RecordingLauncher};
use tasks::ui::run::RunState;
use tasks::ui::scene::{self, Scene};
use tasks::ui::screen::TasksScreen;

/// The drop-down list is a popup the picture does not draw: its scene is checked below, not compared.
const SCENES: [&str; 3] = ["run_head", "run_dialog_empty", "run_dialog_typed"];

/// What the notice line says (in English) for code 2.
const NOTE_FAILED: &str = "Couldn't open it (2)";

fn load(name: &str) -> Scene {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes").join(format!("{name}.json"));
    Scene::load(&path).unwrap_or_else(|e| panic!("{e}"))
}

fn open_with(name: &str, lang: PreviewLang, dpi: u32) -> (Harness<TasksScreen>, Arc<RecordingLauncher>) {
    let launcher = Arc::new(RecordingLauncher::default());
    let exec = Arc::new(RecordingExecutor::default());
    let h = scene::open_with(&load(name), lang, dpi, Tokens::oled(), launcher.clone(), exec)
        .unwrap_or_else(|e| panic!("{e}"));
    (h, launcher)
}

fn centre(r: RectP) -> PointL {
    PointL { x: (r.l + r.r) / 2, y: (r.t + r.b) / 2 }
}

fn run(h: &Harness<TasksScreen>) -> &RunState {
    &h.screen().parts().run
}

fn reqs(l: &RecordingLauncher) -> Vec<LaunchReq> {
    l.reqs.lock().unwrap().clone()
}

#[test]
fn golden_run_every_scene_matches() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden");
    let diff = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("golden").join("tasks");
    for name in SCENES {
        for (lang, tag, dpi) in
            [(PreviewLang::En, "en", 96), (PreviewLang::It, "it", 144), (PreviewLang::En, "en", 192)]
        {
            let (mut h, _) = open_with(name, lang, dpi);
            h.assert_named();
            golden::check(&root, &diff, &format!("{name}/{tag}-{dpi}"), &h.render());
        }
    }
}

/// Writes the scenes' pictures where RUN_SHOTS says (a person looks at them; nothing compares them).
#[test]
#[ignore = "writes pictures for a person to look at: RUN_SHOTS=<folder>"]
fn run_shots() {
    let Ok(dir) = std::env::var("RUN_SHOTS") else { return };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    for name in SCENES {
        for (lang, tag, dpi) in [(PreviewLang::It, "it", 96), (PreviewLang::En, "en", 144)] {
            let (mut h, _) = open_with(name, lang, dpi);
            h.render().write_png(&dir.join(format!("{name}-{tag}.png"))).unwrap_or_else(|e| panic!("{e}"));
        }
    }
}

/// Tab until the focus is on `node` (the sheet cycles its five controls).
fn tab_to(h: &mut Harness<TasksScreen>, node: oled_ui::NodeId) {
    for _ in 0..6 {
        if h.focused() == Some(node) {
            return;
        }
        h.key("Tab");
    }
    assert_eq!(h.focused(), Some(node), "the focus can reach {node:?}");
}

fn open_sheet(name: &str) -> (Harness<TasksScreen>, Arc<RecordingLauncher>) {
    let (mut h, l) = open_with(name, PreviewLang::En, 96);
    h.render();
    h.key("Ctrl+N");
    h.render();
    (h, l)
}

#[test]
fn the_button_is_on_processes_and_ctrl_n_opens_the_sheet_on_details_too() {
    let (mut h, _) = open_with("run_head", PreviewLang::En, 96);
    h.render();
    let b = h.screen().chrome().run_button_rect();
    assert!(!b.is_empty(), "the head has the button");
    assert!(!run(&h).is_open());
    h.click(centre(b));
    assert!(run(&h).is_open(), "a click on the button opens the sheet");
    h.key("Esc");
    assert!(!run(&h).is_open());
    h.key("Ctrl+N");
    assert!(run(&h).is_open(), "Ctrl+N opens it too");
    assert_eq!(h.focused(), Some(run(&h).node(tasks::ui::run::FIELD)), "the focus is in the field");
    h.key("Esc");
    h.key("Ctrl+3");
    h.render();
    assert!(h.screen().chrome().run_button_rect().is_empty(), "no button on Details");
    h.key("Ctrl+N");
    assert!(run(&h).is_open(), "Ctrl+N opens the sheet there too");
    h.key("Esc");
    h.key("Ctrl+2");
    h.key("Ctrl+N");
    assert!(!run(&h).is_open(), "and does nothing on Performance, which has no list");
}

#[test]
fn ok_runs_the_text_once_and_remembers_it() {
    let (mut h, l) = open_sheet("run_head");
    h.type_text("  notepad C:\\Users\\Public\\a.txt ");
    h.key("Enter");
    assert_eq!(reqs(&l), vec![LaunchReq::Run("notepad C:\\Users\\Public\\a.txt".into())], "trimmed, once, by Enter");
    assert!(!run(&h).is_open());
    assert_eq!(h.screen().parts().run.history().len(), 0, "the closed sheet holds nothing");
    h.key("Ctrl+N");
    assert_eq!(run(&h).history(), vec!["notepad C:\\Users\\Public\\a.txt"], "it is the newest entry of the drop-down");
    h.type_text("calc");
    h.render();
    let ok = tasks::ui::run::OK;
    let ok_node = run(&h).node(ok);
    tab_to(&mut h, ok_node);
    h.key("Enter");
    assert_eq!(reqs(&l).len(), 2);
    assert_eq!(reqs(&l)[1], LaunchReq::Run("calc".into()));
}

#[test]
fn nothing_runs_without_ok_or_enter() {
    let (mut h, l) = open_sheet("run_head");
    h.key("Enter");
    assert!(run(&h).is_open() && reqs(&l).is_empty(), "Enter on an empty field runs nothing and keeps the sheet");
    h.type_text("calc");
    h.key("Esc");
    assert!(!run(&h).is_open() && reqs(&l).is_empty(), "Esc closes without running");
    h.key("Ctrl+N");
    h.type_text("calc");
    let cancel = h.screen().parts().run.node(tasks::ui::run::CANCEL);
    tab_to(&mut h, cancel);
    h.key("Enter");
    assert!(!run(&h).is_open() && reqs(&l).is_empty(), "Cancel closes without running");
    h.key("Ctrl+N");
    assert_eq!(run(&h).text(), Some(""), "a new sheet starts empty");
    assert!(reqs(&l).is_empty());
}

#[test]
fn a_failed_run_says_so_in_a_notice() {
    let (mut h, l) = open_sheet("run_head");
    *l.run_result.lock().unwrap() = Some(2);
    h.type_text("nope.exe");
    h.key("Enter");
    assert_eq!(reqs(&l), vec![LaunchReq::Run("nope.exe".into())]);
    assert!(!run(&h).is_open(), "the sheet closes whether or not the start worked");
    assert!(h.a11y_dump().contains(NOTE_FAILED), "{}", h.a11y_dump());
}

#[test]
fn the_drop_down_lists_the_last_ten_newest_first_and_a_pick_fills_the_field() {
    // The scene opened the sheet and its list with Alt+Down.
    let (mut h, l) = open_with("run_dialog_history", PreviewLang::En, 96);
    h.render();
    assert_eq!(run(&h).history().len(), 5);
    assert_eq!(run(&h).history()[0], "notepad C:\\Users\\Public\\readme.txt");
    let shown: Vec<String> =
        h.menus().last().map(|m| m.items.iter().map(|i| format!("{i:?}")).collect()).unwrap_or_default();
    assert_eq!(shown.len(), 5, "the list shows the five entries: {shown:?}");
    assert!(shown[0].contains("notepad") && shown[4].contains("example.com"), "newest first: {shown:?}");
    assert!(run(&h).list_open(), "Alt+Down opened the list");
    assert_eq!(run(&h).highlight(), Some(0), "on the newest entry");
    h.key("Down");
    assert_eq!(run(&h).highlight(), Some(1));
    h.key("Enter");
    assert!(!run(&h).list_open());
    assert_eq!(run(&h).text(), Some("cmd /k ipconfig /all"), "the second entry");
    assert!(reqs(&l).is_empty(), "picking an entry runs nothing");
    h.key("Esc");
    assert!(reqs(&l).is_empty());
}

#[test]
fn the_history_is_capped_at_ten_and_an_equal_entry_moves_up() {
    let (mut h, l) = open_with("run_head", PreviewLang::En, 96);
    for n in 0..12 {
        h.key("Ctrl+N");
        h.type_text(&format!("prog{n}.exe"));
        h.key("Enter");
    }
    h.key("Ctrl+N");
    let list = run(&h).history();
    assert_eq!(list.len(), 10);
    assert_eq!((list[0].as_str(), list[9].as_str()), ("prog11.exe", "prog2.exe"));
    h.type_text("PROG5.exe");
    h.key("Enter");
    h.key("Ctrl+N");
    let list = run(&h).history();
    assert_eq!(list[0], "PROG5.exe");
    assert_eq!(list.iter().filter(|e| e.eq_ignore_ascii_case("prog5.exe")).count(), 1, "merged, not repeated");
    assert_eq!(reqs(&l).len(), 13);
}

#[test]
fn browse_asks_the_launcher_and_the_answer_fills_the_field() {
    let (mut h, l) = open_sheet("run_head");
    let browse = h.screen().parts().run.node(tasks::ui::run::BROWSE);
    tab_to(&mut h, browse);
    h.key("Enter");
    assert_eq!(reqs(&l), vec![LaunchReq::Browse(0)]);
    assert!(run(&h).is_open(), "the sheet waits for the answer");
    h.send(Box::new(BrowseDone(Some("C:\\Program Files\\Quill\\quill.exe".into()))));
    assert_eq!(run(&h).text(), Some("\"C:\\Program Files\\Quill\\quill.exe\""), "a path with a space is quoted");
    assert_eq!(reqs(&l).len(), 1, "a choice in the open dialog runs nothing");
    h.send(Box::new(BrowseDone(None)));
    assert_eq!(run(&h).text(), Some("\"C:\\Program Files\\Quill\\quill.exe\""), "a cancel changes nothing");
}

#[test]
fn the_sheet_takes_every_input_and_the_window_behind_it_gets_none() {
    let (mut h, _) = open_sheet("run_head");
    h.key("Ctrl+2");
    h.render();
    assert_eq!(h.screen().chrome().page(), tasks::model::view::Page::Processes, "the page chords wait");
    assert!(run(&h).is_open());
}