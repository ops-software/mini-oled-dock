//! The command band and the row menu of Processes: what each row kind offers and why a command is refused, the acts
//! through the recording launcher and executor (nothing runs), the notices of a refusal, and the goldens of the band's
//! states (the CI runner's base set, or the local one for looking).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use oled_sysmon::ProcKey;
use oled_ui::geom::PointL;
use oled_ui::harness::{golden, Harness};
use oled_ui::model::{CellOut, ListModel, RowKey, TableModel};
use oled_ui::widgets::CommandBar;
use oled_ui::{CommandId, MenuItem};
use tasks::app::args::PreviewLang;
use tasks::app::exec::tune::{
    PriorityClass, RestartOutcome, Throttle, TuneDone, TuneOutcome, TuneRefusal, TuneVerb, Tuning, UndoEntry,
};
use tasks::app::exec::{ActVerb, RecordingExecutor, Target};
use tasks::app::launch::{search_url, LaunchReq, RecordingLauncher};
use tasks::model::group::AppKey;
use tasks::ui::band::{self, Level, Plan, RowFacts};
use tasks::ui::commands::{
    BAND_PRIORITY, CLOSE_ONLY, COLLAPSE_ROW, COPY_PATH, EFFICIENCY, END_ONLY, END_TREE, EXPAND_ROW, GO_DETAILS,
    OPEN_PATH, PRIO_ABOVE, PRIO_HIGH, PRIO_LOW, PRIO_NORMAL, PRIO_RESTORE, PROPERTIES, RESTART_EXPLORER, SEARCH_ONLINE,
};
use tasks::ui::rows::{group_key, proc_key, COL_STATUS};
use tasks::ui::scene::{self, Scene};
use tasks::ui::screen::{InjectCommand, TasksScreen};

const SCENE: &str = "band";

fn load(name: &str) -> Scene {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes").join(format!("{name}.json"));
    Scene::load(&path).unwrap_or_else(|e| panic!("{e}"))
}

struct Rig {
    h: Harness<TasksScreen>,
    exec: Arc<RecordingExecutor>,
    launcher: Arc<RecordingLauncher>,
    dpi: u32,
}

fn rig_of(scene: &Scene, lang: PreviewLang, dpi: u32) -> Rig {
    let exec = Arc::new(RecordingExecutor::default());
    let launcher = Arc::new(RecordingLauncher::default());
    let h = scene::open(scene, lang, dpi, launcher.clone(), exec.clone()).unwrap_or_else(|e| panic!("{e}"));
    Rig { h, exec, launcher, dpi }
}

fn rig() -> Rig {
    rig_of(&load(SCENE), PreviewLang::En, 96)
}

fn key_of(pid: u32) -> ProcKey {
    ProcKey { pid, created: 133_500_000_000_000_000 + u64::from(pid) * 1000 }
}

/// The row of the group whose oldest member is pid, or of the process itself.
fn row_key(h: &Harness<TasksScreen>, pid: u32) -> RowKey {
    let grouping = h.screen().parts().grouped.grouping();
    let g = grouping.groups.iter().find(|g| g.members.first().is_some_and(|m| m.pid == pid));
    match g {
        Some(g) if matches!(g.key, AppKey::Single(_)) => proc_key(g.members[0]),
        Some(g) => group_key(g.key),
        None => proc_key(key_of(pid)),
    }
}

fn centre_at(h: &Harness<TasksScreen>, key: RowKey, dpi: u32) -> PointL {
    let row = h.screen().table().model().row_of(key).unwrap_or_else(|| panic!("no row"));
    let r = h.screen().table().row_rect(row).expect("row on screen");
    let d = dpi as i32;
    PointL { x: (r.l + r.r) / 2 * 96 / d, y: (r.t + r.b) / 2 * 96 / d }
}

/// Scrolls the table down until the whole row of key is on screen: a name in the window's language can sort the row
/// below the fold.
fn reveal(r: &mut Rig, key: RowKey) {
    let d = r.dpi as i32;
    let v = r.h.screen().table().viewport();
    let mid = PointL { x: (v.l + v.r) / 2 * 96 / d, y: (v.t + v.b) / 2 * 96 / d };
    for _ in 0..40 {
        let t = r.h.screen().table();
        let row = t.model().row_of(key).unwrap_or_else(|| panic!("no row"));
        if t.row_rect(row).is_some_and(|p| p.t >= v.t && p.b <= v.b) {
            return;
        }
        r.h.wheel(mid, -1.0);
        r.h.advance(100);
    }
    panic!("the scroll did not bring the row into view");
}

fn select(r: &mut Rig, pid: u32) -> RowKey {
    let key = row_key(&r.h, pid);
    reveal(r, key);
    let at = centre_at(&r.h, key, r.dpi);
    r.h.click(at);
    key
}

/// Opens the group of pid (select it, then Right).
fn expand(r: &mut Rig, pid: u32) {
    select(r, pid);
    r.h.key("Right");
}

fn bar(h: &Harness<TasksScreen>) -> &CommandBar {
    h.screen().parts().band.bar().expect("the band exists")
}

/// The centre of a button of the band in logical px.
fn button(r: &Rig, id: CommandId) -> PointL {
    let b = bar(&r.h).rect_of(id).unwrap_or_else(|| panic!("button {} is not on the bar", id.0));
    let d = r.dpi as i32;
    PointL { x: (b.l + b.r) / 2 * 96 / d, y: (b.t + b.b) / 2 * 96 / d }
}

/// The plan of the rows of pids, as the band and the menu would work it out.
fn plan_of(r: &mut Rig, pids: &[u32]) -> (Vec<RowFacts>, Plan) {
    let keys: Vec<RowKey> = pids.iter().map(|p| row_key(&r.h, *p)).collect();
    let rows = band::gather(r.h.screen_mut(), &keys, oled_ui::UiLang::EN);
    let p = band::plan(&rows, oled_ui::UiLang::EN);
    (rows, p)
}

fn why(a: &band::Avail) -> String {
    a.why.as_ref().map(ToString::to_string).unwrap_or_default()
}

fn text(m: &MenuItem) -> String {
    match m {
        MenuItem::Custom { label, .. } | MenuItem::Submenu { label, .. } => label.to_string(),
        MenuItem::Header(t) => t.to_string(),
        _ => String::new(),
    }
}

fn custom(items: &[MenuItem], id: CommandId) -> Option<(bool, Option<bool>, Option<String>)> {
    items.iter().find_map(|i| match i {
        MenuItem::Custom { id: x, enabled, checked, note, .. } if *x == id => {
            Some((*enabled, *checked, note.as_ref().map(ToString::to_string)))
        }
        _ => None,
    })
}

fn entry(class: PriorityClass, before: Option<PriorityClass>) -> UndoEntry {
    UndoEntry { first: Tuning { class, throttle: Throttle::Auto }, before_efficiency: before }
}

// ---- what each kind of row offers

#[test]
fn an_app_offers_everything() {
    let mut r = rig();
    let (rows, p) = plan_of(&mut r, &[3000]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "Ember");
    for (name, a) in [
        ("close", &p.close),
        ("end", &p.end),
        ("efficiency", &p.efficiency),
        ("priority", &p.priority),
        ("levels", &p.levels),
        ("open path", &p.open_path),
        ("properties", &p.properties),
        ("search", &p.search),
        ("copy path", &p.copy_path),
    ] {
        assert!(a.enabled, "{name}: {}", why(a));
    }
    assert_eq!(p.level, Some(Level::Set(PriorityClass::AboveNormal)), "the base priority 10");
    assert!(!p.restart && !p.eco_on && p.restore.is_none());
}

#[test]
fn a_hung_app_cannot_be_closed_but_can_be_ended() {
    let mut r = rig();
    let (_, p) = plan_of(&mut r, &[5000]);
    assert!(!p.close.enabled);
    assert_eq!(why(&p.close), "It is not responding: use End task");
    assert!(p.end.enabled);
}

#[test]
fn a_member_has_no_window_and_ends_as_a_tree() {
    let mut r = rig();
    expand(&mut r, 2000);
    let (_, p) = plan_of(&mut r, &[2100]);
    assert!(!p.close.enabled);
    assert_eq!(why(&p.close), "It has no window to close");
    assert!(p.end.enabled && p.end_tree.enabled);
    // An app (a group) ends all its processes already: End process tree is for one process.
    let (_, g) = plan_of(&mut r, &[3000]);
    assert!(!g.end_tree.enabled);
    assert_eq!(why(&g.end_tree), "End task already ends all its processes");
}

#[test]
fn a_critical_process_is_refused_with_the_reason() {
    let mut r = rig();
    let (_, p) = plan_of(&mut r, &[600]);
    for a in [&p.close, &p.end, &p.end_now, &p.efficiency, &p.priority] {
        assert!(!a.enabled);
        assert_eq!(why(a), "Windows stops if this ends");
    }
    // The file's own acts do not depend on the rules.
    assert!(p.open_path.enabled && p.properties.enabled && p.copy_path.enabled && p.search.enabled);
}

#[test]
fn another_sessions_process_keeps_its_own_reason() {
    let mut r = rig();
    let (_, p) = plan_of(&mut r, &[7700]);
    assert!(!p.efficiency.enabled && !p.priority.enabled);
    assert_eq!(why(&p.efficiency), "Only for processes of your session");
    assert_eq!(why(&p.priority), "Only for processes of your session");
}

#[test]
fn the_shell_cannot_be_tuned_but_can_be_restarted() {
    let mut r = rig();
    let (rows, p) = plan_of(&mut r, &[1000]);
    assert!(rows[0].shell.is_some());
    assert!(p.restart);
    assert!(!p.end.enabled && !p.efficiency.enabled);
    assert_eq!(why(&p.end), "The taskbar and desktop would close");
    for pid in [3000, 2100, 600, 7700] {
        assert!(!plan_of(&mut r, &[pid]).1.restart, "pid {pid}");
    }
}

#[test]
fn a_selection_of_two_offers_the_shared_acts_only() {
    let mut r = rig();
    let (rows, p) = plan_of(&mut r, &[3000, 2000]);
    assert_eq!(rows.len(), 2);
    assert!(p.close.enabled && p.end.enabled && p.efficiency.enabled && p.priority.enabled);
    for a in [&p.open_path, &p.properties, &p.copy_path, &p.search] {
        assert!(!a.enabled);
        assert_eq!(why(a), "Select one process for this");
    }
    assert!(!p.restart && !p.expand && !p.collapse);
}

#[test]
fn nothing_selected_offers_nothing() {
    let mut r = rig();
    let (rows, p) = plan_of(&mut r, &[]);
    assert!(rows.is_empty());
    assert!(!p.close.enabled && !p.end.enabled && !p.efficiency.enabled && !p.open_path.enabled);
    assert!(bar(&r.h).visible().is_empty(), "the band shows only its sentence");
}

#[test]
fn the_main_window_of_a_group_gives_a_true_reason_for_close() {
    let mut r = rig();
    expand(&mut r, 2000);
    let member = proc_key(key_of(2000));
    let rows = band::gather(r.h.screen_mut(), &[member], oled_ui::UiLang::EN);
    let p = band::plan(&rows, oled_ui::UiLang::EN);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].windows > 0, "the member owns the window");
    assert!(!p.close.enabled);
    assert_ne!(why(&p.close), "It has no window to close", "it has one");
    assert_eq!(why(&p.close), "Close is for the app's windows: use End task here");
    assert!(p.end.enabled);
}

#[test]
fn end_now_is_off_for_part_of_windows_with_its_reason() {
    let mut r = rig();
    let (rows, p) = plan_of(&mut r, &[900]);
    assert_eq!(rows[0].verb, tasks::ui::actions::RowVerb::EndTask);
    assert!(p.end.enabled, "End task stays");
    assert!(!p.end_now.enabled);
    assert_eq!(why(&p.end_now), "Part of Windows can only be ended with End task");
    // The same row's menu pick of End now ends nothing.
    select(&mut r, 900);
    r.h.send(Box::new(InjectCommand(tasks::ui::commands::END_NOW)));
    assert!(r.exec.batches.lock().unwrap().is_empty());
}

// ---- the menus of the band act on the rows they were built for

/// The scene without Ember (3000, 3100): its frame, as the sampler would send it once Ember has exited.
fn frame_without_ember() -> tasks::engine::frame::Frame {
    let mut s = load(SCENE);
    s.procs.retain(|p| p.pid != 3000 && p.pid != 3100);
    s.windows.retain(|w| w.pid != 3000);
    s.frames().pop().expect("a frame")
}

fn open_more(r: &mut Rig) {
    let at = more_button(r);
    r.h.click(at);
    assert!(!r.h.menus().is_empty(), "the More menu is open");
}

#[test]
fn a_band_menu_acts_on_its_rows_even_when_they_are_gone() {
    for menu in ["more", "priority"] {
        let mut r = rig();
        let row = select(&mut r, 3000);
        if menu == "more" {
            open_more(&mut r);
        } else {
            r.h.click(button(&r, BAND_PRIORITY));
        }
        assert_eq!(r.h.screen().parts().actions.menu_target(), Some(&[row][..]), "{menu}: built for the selection");
        r.h.send(Box::new(tasks::ui::screen::InjectFrame(frame_without_ember())));
        assert!(r.h.screen().table().model().row_of(row).is_none(), "Ember is gone");
        let pick = if menu == "more" { tasks::ui::commands::END_NOW } else { PRIO_HIGH };
        r.h.send(Box::new(InjectCommand(pick)));
        assert!(r.exec.batches.lock().unwrap().is_empty(), "{menu}: nothing ended for a neighbour row");
        assert!(r.exec.tunes.lock().unwrap().is_empty(), "{menu}: nothing re-prioritised for a neighbour row");
    }
}

#[test]
fn a_pick_of_a_band_menu_is_a_menu_pick_for_the_rows_it_names() {
    let mut r = rig();
    let row = select(&mut r, 3000);
    open_more(&mut r);
    r.h.send(Box::new(InjectCommand(tasks::ui::commands::END_NOW)));
    let batches = r.exec.batches.lock().unwrap();
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].targets[0].row, row);
}

#[test]
fn the_band_never_falls_back_to_the_focused_row() {
    let mut r = rig();
    select(&mut r, 3000);
    r.h.key("Ctrl+Space");
    assert!(bar(&r.h).visible().is_empty(), "nothing selected: the band shows only its sentence");
    r.h.send(Box::new(InjectCommand(END_ONLY)));
    r.h.send(Box::new(InjectCommand(CLOSE_ONLY)));
    r.h.send(Box::new(InjectCommand(PRIO_HIGH)));
    assert!(r.exec.batches.lock().unwrap().is_empty() && r.exec.tunes.lock().unwrap().is_empty());
}

// ---- priority

#[test]
fn realtime_is_shown_and_never_offered() {
    let mut s = load(SCENE);
    s.procs.iter_mut().filter(|p| p.pid == 3000 || p.pid == 3100).for_each(|p| p.base_prio = 24);
    let mut r = rig_of(&s, PreviewLang::En, 96);
    let (_, p) = plan_of(&mut r, &[3000]);
    assert_eq!(p.level, Some(Level::Realtime));
    assert!(p.priority.enabled && !p.levels.enabled);
    assert_eq!(why(&p.levels), "Realtime is shown here and never changed");
    let items = band::priority_items(&p, oled_ui::UiLang::EN);
    assert_eq!(items.len(), 5, "five levels, no sixth");
    for i in &items {
        let (enabled, checked) = match i {
            MenuItem::Custom { enabled, checked, .. } => (*enabled, *checked),
            other => panic!("{other:?}"),
        };
        assert!(!enabled && checked == Some(false));
        assert!(!text(i).to_lowercase().contains("realtime"), "{}", text(i));
    }
    // The band's label says so, and a command for a level changes nothing.
    select(&mut r, 3000);
    assert_eq!(bar(&r.h).item(BAND_PRIORITY).map(|i| i.label.to_string()).as_deref(), Some("Priority: Realtime"));
    r.h.send(Box::new(InjectCommand(PRIO_HIGH)));
    assert!(r.exec.tunes.lock().unwrap().is_empty());
}

#[test]
fn no_menu_ever_offers_realtime() {
    for base in [0, 4, 6, 8, 10, 13, 24] {
        let mut s = load(SCENE);
        s.procs.iter_mut().filter(|p| p.pid == 3000).for_each(|p| p.base_prio = base);
        let mut r = rig_of(&s, PreviewLang::En, 96);
        let (_, p) = plan_of(&mut r, &[3000]);
        for i in band::priority_items(&p, oled_ui::UiLang::EN) {
            assert!(!text(&i).to_lowercase().contains("realtime"), "base {base}: {}", text(&i));
        }
        assert!(band::LEVELS.iter().all(|l| l.0 != PriorityClass::Idle || l.1 == PRIO_LOW));
    }
}

#[test]
fn the_current_level_is_checked_in_the_priority_menu() {
    let mut r = rig();
    select(&mut r, 3000);
    r.h.click(button(&r, BAND_PRIORITY));
    let items = r.h.menus().last().expect("the priority menu").items.clone();
    let names: Vec<String> = items.iter().map(text).collect();
    assert_eq!(names, ["High", "Above normal", "Normal", "Below normal", "Low"]);
    assert_eq!(custom(&items, PRIO_ABOVE).map(|c| c.1), Some(Some(true)));
    assert_eq!(custom(&items, PRIO_NORMAL).map(|c| c.1), Some(Some(false)));
    assert!(custom(&items, PRIO_RESTORE).is_none(), "nothing changed in this session: nothing to restore");
}

#[test]
fn a_change_of_this_session_can_be_put_back() {
    let mut r = rig();
    r.exec.book.lock().unwrap().set(key_of(3000), Some(entry(PriorityClass::Normal, None)));
    select(&mut r, 3000);
    r.h.click(button(&r, BAND_PRIORITY));
    let items = r.h.menus().last().expect("the priority menu").items.clone();
    let restore = custom(&items, PRIO_RESTORE).expect("the restore entry");
    assert!(restore.0);
    assert_eq!(items.iter().map(text).next_back().as_deref(), Some("Restore Normal"));
    r.h.key("Esc");
    r.h.send(Box::new(InjectCommand(PRIO_RESTORE)));
    let tunes = r.exec.tunes.lock().unwrap().clone();
    assert_eq!(tunes.len(), 1);
    assert_eq!(tunes[0].verb, TuneVerb::Restore);
    assert_eq!(tunes[0].targets[0].members, vec![key_of(3000)], "only the process this session changed");
}

#[test]
fn a_level_goes_out_as_a_batch_for_every_member() {
    let mut r = rig();
    let row = select(&mut r, 3000);
    r.h.send(Box::new(InjectCommand(PRIO_HIGH)));
    let tunes = r.exec.tunes.lock().unwrap().clone();
    assert_eq!(tunes.len(), 1);
    assert_eq!(tunes[0].verb, TuneVerb::Priority(PriorityClass::High));
    assert_eq!(tunes[0].targets.len(), 1);
    assert_eq!(tunes[0].targets[0].row, row);
    assert_eq!(tunes[0].targets[0].members, vec![key_of(3000), key_of(3100)]);
}

// ---- efficiency mode

#[test]
fn efficiency_toggles_and_shows_in_the_status_column() {
    let mut r = rig();
    let row = select(&mut r, 3000);
    assert!(!bar(&r.h).item(EFFICIENCY).expect("button").on);
    r.h.click(button(&r, EFFICIENCY));
    let tunes = r.exec.tunes.lock().unwrap().clone();
    assert_eq!(tunes.len(), 1);
    assert_eq!(tunes[0].verb, TuneVerb::Efficiency(true));
    // The executor answers: the book holds the change, the row says so and the button is on.
    for pid in [3000, 3100] {
        r.exec
            .book
            .lock()
            .unwrap()
            .set(key_of(pid), Some(entry(PriorityClass::AboveNormal, Some(PriorityClass::AboveNormal))));
    }
    r.h.send(Box::new(TuneDone::Process {
        row,
        verb: TuneVerb::Efficiency(true),
        members: vec![
            (key_of(3000), TuneOutcome::Done(done_reading())),
            (key_of(3100), TuneOutcome::Done(done_reading())),
        ],
    }));
    assert!(bar(&r.h).item(EFFICIENCY).expect("button").on, "on while the selection is in efficiency mode");
    let status = status_text(&r, row);
    assert_eq!(status, "Efficiency");
    r.h.click(button(&r, EFFICIENCY));
    let tunes = r.exec.tunes.lock().unwrap().clone();
    assert_eq!(tunes.last().map(|t| t.verb), Some(TuneVerb::Efficiency(false)), "the second click puts it back");
}

fn done_reading() -> tasks::app::exec::tune::Reading {
    tasks::app::exec::tune::Reading {
        class: tasks::app::exec::tune::Class::Level(PriorityClass::Idle),
        throttle: Some(Throttle::On),
    }
}

fn status_text(r: &Rig, row: RowKey) -> String {
    let i = r.h.screen().table().model().row_of(row).expect("the row");
    let mut out = CellOut::default();
    r.h.screen().table().model().cell(i, COL_STATUS, &mut out);
    out.text.clone()
}

// ---- the acts of the file

#[test]
fn open_path_goes_to_folio_beside_tasks_else_to_the_shell() {
    let mut r = rig();
    select(&mut r, 3000);
    r.h.click(button(&r, OPEN_PATH));
    let file = PathBuf::from(r"C:\Games\Ember\ember.exe");
    assert_eq!(r.launcher.reqs.lock().unwrap().clone(), [LaunchReq::ShellSelect(file.clone())]);
    *r.launcher.files.lock().unwrap() = Some(PathBuf::from(r"C:\Suite\files.exe"));
    r.h.click(button(&r, OPEN_PATH));
    let reqs = r.launcher.reqs.lock().unwrap().clone();
    assert_eq!(reqs[1], LaunchReq::FolioSelect(PathBuf::from(r"C:\Suite\files.exe"), file));
}

#[test]
fn properties_search_and_copy_are_one_act_each() {
    let mut r = rig();
    select(&mut r, 3000);
    r.h.click(button(&r, PROPERTIES));
    assert_eq!(
        r.launcher.reqs.lock().unwrap().clone(),
        [LaunchReq::Properties(PathBuf::from(r"C:\Games\Ember\ember.exe"))]
    );
    // Search online and Copy path are in More; their commands do the same from the menu.
    r.h.send(Box::new(InjectCommand(SEARCH_ONLINE)));
    let reqs = r.launcher.reqs.lock().unwrap().clone();
    assert_eq!(reqs[1], LaunchReq::Launch(search_url("Ember", "process")));
    assert_eq!(reqs[1], LaunchReq::Launch("https://www.bing.com/search?q=Ember%20process".to_string()));
    r.h.send(Box::new(InjectCommand(COPY_PATH)));
    assert_eq!(r.h.clipboard().text.as_deref(), Some(r"C:\Games\Ember\ember.exe"));
    assert_eq!(r.launcher.reqs.lock().unwrap().len(), 2, "copying starts nothing");
}

#[test]
fn nothing_goes_online_until_the_click() {
    let mut r = rig();
    select(&mut r, 3000);
    r.h.click(button(&r, BAND_PRIORITY));
    r.h.key("Esc");
    assert!(r.launcher.reqs.lock().unwrap().is_empty(), "selecting and browsing the band opens nothing");
}

// ---- Explorer

#[test]
fn restart_explorer_is_asked_on_the_shell_row_only() {
    let mut r = rig();
    let row = select(&mut r, 1000);
    r.h.click(button(&r, tasks::ui::commands::BAND_PRIORITY));
    r.h.key("Esc");
    r.h.send(Box::new(InjectCommand(RESTART_EXPLORER)));
    let restarts = r.exec.restarts.lock().unwrap().clone();
    assert_eq!(restarts.len(), 1);
    assert_eq!(restarts[0].row, row);
    assert_eq!(restarts[0].shell, key_of(1000));
    // Another row is never restarted, whatever sends the command.
    select(&mut r, 3000);
    r.h.send(Box::new(InjectCommand(RESTART_EXPLORER)));
    assert_eq!(r.exec.restarts.lock().unwrap().len(), 1);
}

#[test]
fn only_the_shells_menus_carry_the_restart() {
    let mut r = rig();
    expand(&mut r, 2000);
    for (pid, has) in [(1000, true), (3000, false), (2100, false)] {
        let key = row_key(&r.h, pid);
        let at = centre_at(&r.h, key, 96);
        r.h.right_click(at);
        let items = r.h.menus().last().expect("a menu").items.clone();
        assert_eq!(custom(&items, RESTART_EXPLORER).is_some(), has, "pid {pid}");
        r.h.key("Esc");
    }
}

// ---- the row menu

#[test]
fn the_row_menu_has_the_acts_of_the_band() {
    let mut r = rig();
    let key = row_key(&r.h, 3000);
    let at = centre_at(&r.h, key, 96);
    r.h.right_click(at);
    let items = r.h.menus().last().expect("a menu").items.clone();
    let labels: Vec<String> = items.iter().map(text).collect();
    assert_eq!(
        labels,
        [
            "Ember · 2 processes",
            "Close Ember",
            "End Ember",
            "End now",
            "",
            "Efficiency mode",
            "Priority: Above normal",
            "",
            "Open file location",
            "Search online",
            "Properties",
            "Copy path",
            "",
            "Go to details",
            "Expand",
            "",
            "Open Windows Task Manager",
        ]
    );
    assert!(custom(&items, EFFICIENCY).is_some_and(|c| c.1 == Some(false)));
    assert!(custom(&items, GO_DETAILS).is_some_and(|c| c.0), "Go to details is offered on Processes");
    assert!(custom(&items, END_TREE).is_none(), "an app ends whole; the tree is for a process");
    r.h.key("Esc");
    expand(&mut r, 2000);
    let key = row_key(&r.h, 2100);
    let at = centre_at(&r.h, key, 96);
    r.h.right_click(at);
    let items = r.h.menus().last().expect("a menu").items.clone();
    assert!(custom(&items, END_TREE).is_some_and(|c| c.0));
    assert!(custom(&items, END_ONLY).is_none() && custom(&items, CLOSE_ONLY).is_none());
}

#[test]
fn expand_and_collapse_follow_the_row() {
    let mut r = rig();
    let key = row_key(&r.h, 2000);
    let at = centre_at(&r.h, key, 96);
    r.h.right_click(at);
    let items = r.h.menus().last().expect("a menu").items.clone();
    assert!(custom(&items, EXPAND_ROW).is_some() && custom(&items, COLLAPSE_ROW).is_none());
    r.h.key("Esc");
    r.h.send(Box::new(InjectCommand(EXPAND_ROW)));
    let rows = |r: &Rig| r.h.screen().table().model().len();
    assert!(rows(&r) > 0);
    let at = centre_at(&r.h, key, 96);
    r.h.right_click(at);
    let items = r.h.menus().last().expect("a menu").items.clone();
    assert!(custom(&items, COLLAPSE_ROW).is_some() && custom(&items, EXPAND_ROW).is_none(), "open now");
}

// ---- tooltips

#[test]
fn the_tooltips_say_what_the_buttons_do_and_why_not() {
    let mut r = rig();
    select(&mut r, 3000);
    let d = |r: &Rig, id| bar(&r.h).description_of(id).map(|t| t.to_string()).unwrap_or_default();
    assert!(d(&r, END_ONLY).starts_with("End Ember: unsaved work is lost"), "{}", d(&r, END_ONLY));
    assert!(d(&r, CLOSE_ONLY).starts_with("Closes the window of Ember"), "{}", d(&r, CLOSE_ONLY));
    assert!(d(&r, CLOSE_ONLY).ends_with("Del"), "the key of Close: {}", d(&r, CLOSE_ONLY));
    select(&mut r, 600);
    assert_eq!(d(&r, END_ONLY), "Windows stops if this ends");
    assert_eq!(d(&r, EFFICIENCY), "Windows stops if this ends");
    select(&mut r, 7700);
    assert_eq!(d(&r, EFFICIENCY), "Only for processes of your session");
    assert_eq!(d(&r, BAND_PRIORITY), "Only for processes of your session");
}

/// Selects the rows of pids (of one section: Grouped keeps a selection inside one): a click on the first, then for each
/// other one the focus moved to it (Ctrl+arrows) and Ctrl+Space.
fn pick(r: &mut Rig, pids: &[u32]) {
    let Some((first, rest)) = pids.split_first() else { return };
    select(r, *first);
    for pid in rest {
        let key = row_key(&r.h, *pid);
        let want = r.h.screen().table().model().row_of(key).expect("the row");
        for _ in 0..64 {
            let table = r.h.screen().table();
            let at = table.focused().and_then(|f| table.model().row_of(f));
            match at {
                Some(i) if i == want => break,
                Some(i) if i < want => r.h.key("Ctrl+Down"),
                _ => r.h.key("Ctrl+Up"),
            };
        }
        r.h.key("Ctrl+Space");
        assert!(r.h.screen().table().selection().contains(key), "row of {pid} selected");
    }
    let mut n = 0;
    r.h.screen().table().selection().for_each(r.h.screen().table().model(), &mut |_, _| n += 1);
    assert_eq!(n, pids.len(), "every row of {pids:?} is selected");
}

/// What the executor was asked: each batch's verb and targets.
fn acts(r: &Rig) -> Vec<(ActVerb, Vec<Target>)> {
    r.exec.batches.lock().unwrap().iter().map(|b| (b.verb, b.targets.clone())).collect()
}

/// A tooltip names Del only where Del does what its button does: on Close when every selected row closes, on End for
/// one row that ends. A mixed selection names no key (Del would also end the hung app that Close leaves alone), nor
/// does a Part of Windows row (Del is refused there).
#[test]
fn a_tooltip_names_del_only_where_del_does_what_the_button_does() {
    let d = |r: &Rig, id| bar(&r.h).description_of(id).map(|t| t.to_string()).unwrap_or_default();
    // Ember (Close), Syncer (End), dwm (End task), Ember with Quill (hung: End), Ember with Orbit (both Close).
    let cases: [(&[u32], Option<CommandId>); 5] = [
        (&[3000], Some(CLOSE_ONLY)),
        (&[7000], Some(END_ONLY)),
        (&[900], None),
        (&[3000, 5000], None),
        (&[3000, 2000], Some(CLOSE_ONLY)),
    ];
    for (pids, keyed) in cases {
        let mut by_button = rig();
        pick(&mut by_button, pids);
        let with_del: Vec<CommandId> =
            [CLOSE_ONLY, END_ONLY].into_iter().filter(|id| d(&by_button, *id).ends_with("Del")).collect();
        assert_eq!(with_del, keyed.into_iter().collect::<Vec<_>>(), "{pids:?}: the buttons that name Del");
        let Some(id) = keyed else { continue };
        let at = button(&by_button, id);
        by_button.h.click(at);
        let mut by_key = rig();
        pick(&mut by_key, pids);
        by_key.h.key("Del");
        assert!(!acts(&by_button).is_empty(), "{pids:?}: the button acted");
        assert_eq!(acts(&by_key), acts(&by_button), "{pids:?}: Del does what the button that names it does");
    }
}

/// End on a Part of Windows row says what ending it risks, as its row menu's End task does, and names no key: Del is
/// refused there with the notice line.
#[test]
fn a_part_of_windows_end_tip_says_what_ending_it_risks() {
    let mut r = rig();
    let (rows, _) = plan_of(&mut r, &[900]);
    assert_eq!(rows[0].verb, tasks::ui::actions::RowVerb::EndTask);
    select(&mut r, 900);
    let tip = bar(&r.h).description_of(END_ONLY).map(|t| t.to_string()).unwrap_or_default();
    assert_eq!(tip, format!("End {}: Windows may need it; other things can close with it", rows[0].name));
    r.h.key("Del");
    assert!(r.exec.batches.lock().unwrap().is_empty(), "Del ends no Part of Windows process");
    assert!(r.h.screen().notices_shown(), "the notice line says the menu is the way");
}

// ---- what comes back

#[test]
fn a_refusal_is_said_in_the_notice_line() {
    let mut r = rig();
    let row = select(&mut r, 3000);
    assert!(!r.h.screen().notices_shown());
    r.h.send(Box::new(TuneDone::Process {
        row,
        verb: TuneVerb::Priority(PriorityClass::High),
        members: vec![
            (key_of(3000), TuneOutcome::Done(done_reading())),
            (key_of(3100), TuneOutcome::Refused(TuneRefusal::NotYours)),
        ],
    }));
    assert!(r.h.screen().notices_shown(), "one member refused: the notice names it");
    r.h.key("Esc");
    r.h.send(Box::new(TuneDone::Process {
        row,
        verb: TuneVerb::Priority(PriorityClass::High),
        members: vec![(key_of(3000), TuneOutcome::Done(done_reading()))],
    }));
    assert!(!r.h.screen().notices_shown(), "a change that was made says nothing");
    r.h.send(Box::new(TuneDone::Explorer { row, outcome: RestartOutcome::Back }));
    assert!(!r.h.screen().notices_shown());
    r.h.send(Box::new(TuneDone::Explorer { row, outcome: RestartOutcome::Failed(5) }));
    assert!(r.h.screen().notices_shown());
}

// ---- folding

#[test]
fn a_narrow_band_folds_the_rightmost_buttons_first() {
    let mut s = load(SCENE);
    s.size = [760, 640];
    let mut r = rig_of(&s, PreviewLang::En, 96);
    select(&mut r, 3000);
    let folded = bar(&r.h).folded_ids();
    assert!(folded.contains(&PROPERTIES), "{folded:?}");
    assert!(![CLOSE_ONLY, END_ONLY].iter().any(|id| folded.contains(id)), "Close and End are never folded");
    let visible = bar(&r.h).visible();
    assert!(visible.contains(&CLOSE_ONLY) && visible.contains(&END_ONLY));
    let items = r.h.screen().parts().band.bar().expect("bar").more_menu(Vec::new());
    assert!(items.len() >= folded.len());
    r.h.assert_named();
}

#[test]
fn a_wide_band_folds_nothing() {
    let mut r = rig();
    select(&mut r, 3000);
    assert!(bar(&r.h).folded_ids().is_empty(), "{:?}", bar(&r.h).folded_ids());
}

// ---- the goldens

fn cell_name(lang: PreviewLang, dpi: u32) -> String {
    let l = match lang {
        PreviewLang::En => "en",
        PreviewLang::It => "it",
        PreviewLang::Pseudo => "pseudo",
    };
    format!("{l}-{dpi}")
}

fn matrix() -> Vec<(PreviewLang, u32)> {
    vec![(PreviewLang::En, 96), (PreviewLang::It, 96), (PreviewLang::En, 144), (PreviewLang::Pseudo, 144)]
}

/// The scene driven into one state of the band.
fn state(page: &str, lang: PreviewLang, dpi: u32) -> Rig {
    let mut s = load(SCENE);
    if page == "band_narrow" {
        s.size = [760, 640];
    }
    let mut r = rig_of(&s, lang, dpi);
    match page {
        "band_empty" => {}
        "band_app" => {
            select(&mut r, 3000);
        }
        "band_member" => {
            select(&mut r, 2000);
            r.h.key("Right");
            r.h.advance(400);
            r.h.key("Down");
            r.h.advance(400);
        }
        "band_critical" => {
            select(&mut r, 600);
        }
        "band_eco" => {
            r.exec
                .book
                .lock()
                .unwrap()
                .set(key_of(3000), Some(entry(PriorityClass::AboveNormal, Some(PriorityClass::AboveNormal))));
            r.exec
                .book
                .lock()
                .unwrap()
                .set(key_of(3100), Some(entry(PriorityClass::AboveNormal, Some(PriorityClass::AboveNormal))));
            select(&mut r, 3000);
        }
        "band_priority" => {
            r.exec.book.lock().unwrap().set(key_of(3000), Some(entry(PriorityClass::Normal, None)));
            select(&mut r, 3000);
            let at = button(&r, BAND_PRIORITY);
            r.h.click(at);
        }
        "band_more_explorer" => {
            select(&mut r, 1000);
            let at = more_button(&r);
            r.h.click(at);
        }
        "band_more_windows" => {
            select(&mut r, 900);
            let at = more_button(&r);
            r.h.click(at);
        }
        "band_narrow" => {
            select(&mut r, 3000);
        }
        "band_menu_row" => {
            let key = row_key(&r.h, 3000);
            let at = centre_at(&r.h, key, dpi);
            r.h.right_click(at);
        }
        other => panic!("no state {other}"),
    }
    r
}

fn more_button(r: &Rig) -> PointL {
    // The More button is the last of the bar: right of every other button.
    let last = bar(&r.h).visible().last().copied().expect("a button");
    let b = bar(&r.h).rect_of(last).expect("rect");
    let d = r.dpi as i32;
    PointL { x: (b.r + 40 * d / 96) * 96 / d, y: (b.t + b.b) / 2 * 96 / d }
}

const PAGES: [&str; 10] = [
    "band_empty",
    "band_app",
    "band_member",
    "band_critical",
    "band_eco",
    "band_priority",
    "band_more_explorer",
    "band_more_windows",
    "band_narrow",
    "band_menu_row",
];

#[test]
fn golden_band_states_match() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden");
    let diff = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("golden").join("tasks");
    let shots = std::env::var_os("TASKS_BAND_SHOTS").map(PathBuf::from);
    for page in PAGES {
        for (lang, dpi) in matrix() {
            let mut r = state(page, lang, dpi);
            r.h.assert_named();
            let img = r.h.render();
            let menu = r.h.menu_image(0);
            if let Some(dir) = &shots {
                let _ = std::fs::create_dir_all(dir);
                let name = cell_name(lang, dpi);
                let _ = img.write_png(&dir.join(format!("{page}-{name}.png")));
                if let Some(m) = &menu {
                    let _ = m.write_png(&dir.join(format!("{page}-{name}-menu.png")));
                }
            }
            golden::check(&root, &diff, &format!("{page}/{}", cell_name(lang, dpi)), &img);
            if let Some(m) = menu {
                golden::check(&root, &diff, &format!("{page}_menu/{}", cell_name(lang, dpi)), &m);
            }
            if lang == PreviewLang::En && dpi == 96 {
                golden::check_text(&root, &diff, &format!("{page}/a11y.txt"), &r.h.a11y_dump());
            }
        }
    }
}
