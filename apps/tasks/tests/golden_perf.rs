//! The Performance page's goldens on the kit's matrix and the checks over what it says and does: the list and its keys, the
//! read-out, the grid of processors, the "who uses" list, the data copy and the sampler's needs.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use oled_ui::harness::{golden, Harness};
use oled_ui::model::Selection;
use oled_ui::theme::{Corners, HcColors, Preset, SysOverlay, ThemeSpec, Tokens};
use oled_ui::{PointL, RectP};
use tasks::app::args::PreviewLang;
use tasks::app::exec::RecordingExecutor;
use tasks::app::launch::RecordingLauncher;
use tasks::app::sampling::{control_of, ControlInputs};
use tasks::engine::need::Need;
use tasks::model::group::AppKey;
use tasks::model::view::Page;
use tasks::ui::perf::data::Res;
use tasks::ui::rows::{group_key, proc_key};
use tasks::ui::scene::{self, Scene};
use tasks::ui::screen::{InjectCommand, TasksScreen};

const SCENES: [&str; 14] = [
    "perf_cpu",
    "perf_cpu_narrow",
    "perf_cpu_chart_focus",
    "perf_cpu_short",
    "perf_cpu_first_samples",
    "perf_cpu_many",
    "perf_memory_high",
    "perf_memory",
    "perf_cpu_who_hover",
    "perf_disk_ssd",
    "perf_disk_hdd_idle",
    "perf_net_wifi",
    "perf_net_ethernet_off",
    "perf_list_many",
];

fn load(name: &str) -> Scene {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes").join(format!("{name}.json"));
    Scene::load(&path).unwrap_or_else(|e| panic!("{e}"))
}

fn open_with(scene: &Scene, lang: PreviewLang, dpi: u32, tokens: Tokens) -> Harness<TasksScreen> {
    let launcher = Arc::new(RecordingLauncher::default());
    let exec = Arc::new(RecordingExecutor::default());
    scene::open_with(scene, lang, dpi, tokens, launcher, exec).unwrap_or_else(|e| panic!("{e}"))
}

fn open(name: &str, lang: PreviewLang) -> Harness<TasksScreen> {
    open_with(&load(name), lang, 96, Tokens::oled())
}

fn centre(r: RectP) -> PointL {
    PointL { x: (r.l + r.r) / 2, y: (r.t + r.b) / 2 }
}

const HC_BLACK: HcColors = HcColors {
    window: (0, 0, 0),
    window_text: (255, 255, 255),
    highlight: (26, 235, 255),
    highlight_text: (0, 0, 0),
    gray_text: (63, 242, 63),
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Theme {
    Oled,
    Contrast,
    HighContrast,
}

#[derive(Clone, Copy)]
struct Cell {
    lang: PreviewLang,
    dpi: u32,
    theme: Theme,
}

impl Cell {
    fn name(&self) -> String {
        let lang = match self.lang {
            PreviewLang::En => "en",
            PreviewLang::It => "it",
            PreviewLang::Pseudo => "pseudo",
        };
        let theme = match self.theme {
            Theme::Oled => "",
            Theme::Contrast => "-contrast",
            Theme::HighContrast => "-hc",
        };
        format!("{lang}-{}{theme}", self.dpi)
    }

    fn tokens(&self) -> Tokens {
        let mut spec = ThemeSpec::oled();
        match self.theme {
            Theme::Oled => Tokens::resolve(&spec, &SysOverlay::none()),
            Theme::Contrast => {
                spec.look.preset = Preset::Contrast;
                spec.look.knobs.corners = Corners::Square;
                Tokens::resolve(&spec, &SysOverlay::none())
            }
            Theme::HighContrast => {
                Tokens::resolve(&spec, &SysOverlay { high_contrast: Some(HC_BLACK), ..SysOverlay::none() })
            }
        }
    }
}

/// The kit's matrix: 12 cells.
fn matrix() -> Vec<Cell> {
    let mut v = Vec::new();
    for lang in [PreviewLang::En, PreviewLang::It] {
        for dpi in [96, 120, 144, 192] {
            v.push(Cell { lang, dpi, theme: Theme::Oled });
        }
    }
    v.push(Cell { lang: PreviewLang::Pseudo, dpi: 144, theme: Theme::Oled });
    v.push(Cell { lang: PreviewLang::En, dpi: 144, theme: Theme::Contrast });
    v.push(Cell { lang: PreviewLang::En, dpi: 144, theme: Theme::HighContrast });
    v.push(Cell { lang: PreviewLang::En, dpi: 96, theme: Theme::HighContrast });
    v
}

#[test]
fn golden_perf_every_scene_matches() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden");
    let diff = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("golden").join("tasks");
    for name in SCENES {
        let scene = load(name);
        for c in matrix() {
            let mut h = open_with(&scene, c.lang, c.dpi, c.tokens());
            h.assert_named();
            golden::check(&root, &diff, &format!("{name}/{}", c.name()), &h.render());
        }
    }
}

/// Writes the scenes' pictures where PERF_SHOTS says (a person looks at them; nothing compares them).
#[test]
#[ignore = "writes pictures for a person to look at: PERF_SHOTS=<folder>"]
fn perf_shots() {
    let Ok(dir) = std::env::var("PERF_SHOTS") else { return };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    for name in SCENES {
        for (lang, tag, dpi, theme) in [
            (PreviewLang::It, "it", 96, Theme::Oled),
            (PreviewLang::En, "en", 144, Theme::Oled),
            (PreviewLang::En, "hc", 96, Theme::HighContrast),
        ] {
            let c = Cell { lang, dpi, theme };
            let mut h = open_with(&load(name), c.lang, c.dpi, c.tokens());
            h.render().write_png(&dir.join(format!("{name}-{tag}.png"))).unwrap_or_else(|e| panic!("{e}"));
        }
    }
}

#[test]
fn the_page_opens_on_cpu_with_the_list_and_the_pane() {
    let mut h = open("perf_cpu", PreviewLang::En);
    h.render();
    let s = h.screen();
    assert_eq!(s.chrome().page(), Page::Performance);
    assert_eq!(s.perf().selected(), Res::Cpu);
    assert_eq!(
        s.perf().resources(),
        vec![Res::Cpu, Res::Memory, Res::Disk(0), Res::Disk(1), Res::Net(1), Res::Net(2)],
        "the disks and the adapters follow CPU and Memory"
    );
}

#[test]
fn needs_follow_the_page() {
    let on = ControlInputs { page: Page::Performance, active: true, ..ControlInputs::default() };
    let n = |i: &ControlInputs| control_of(i, &tasks::app::options::TasksOptions::default(), 0).need;
    let need = n(&on);
    assert!(need.has(Need::PerCore) && need.has(Need::CpuFacts), "the processors and their clock");
    assert!(need.has(Need::Disks) && need.has(Need::Nics), "the disks and adapters the page lists");
    let off = n(&ControlInputs { page: Page::Processes, ..on });
    assert!(!off.has(Need::CpuFacts), "Processes without the strip's CPU cell does not read the clock");
}

// ---- the list

fn focus_list(h: &mut Harness<TasksScreen>) {
    for _ in 0..6 {
        if h.focused().map(|n| n.owner()) == Some(tasks::ui::perf::LIST) {
            return;
        }
        h.key("F6");
    }
    panic!("F6 did not reach the list");
}

fn focus_chart(h: &mut Harness<TasksScreen>) {
    let chart = h.screen().perf().chart_node();
    for _ in 0..24 {
        if h.focused() == Some(chart) {
            return;
        }
        h.key("Tab");
    }
    panic!("Tab did not reach the chart");
}

fn page_res(h: &Harness<TasksScreen>) -> Option<Res> {
    h.screen().perf().page().map(|p| p.res)
}

#[test]
fn the_list_has_cpu_and_memory_in_items_of_68_four_apart_in_256() {
    let mut h = open_with(&load("perf_cpu"), PreviewLang::En, 96, Tokens::oled());
    h.render();
    let p = h.screen().perf();
    let (list, view) = p.rects();
    assert_eq!(list.w(), 256, "the list is 256 wide");
    assert_eq!(view.l, list.r, "the pane starts where the list ends");
    let (a, b) = (p.item_rect(0), p.item_rect(1));
    assert_eq!((a.h(), b.h()), (68, 68));
    assert_eq!(b.t - a.b, 4, "4 apart");
    assert_eq!(a.t - list.t, 8, "padding 8");
    let names: Vec<_> = p.items().iter().map(|i| (i.name.as_str(), i.line.as_str())).collect();
    assert_eq!(
        names,
        vec![
            ("CPU", "34 % \u{b7} 3.42 GHz"),
            ("Memory", "58 % \u{b7} 18.4 GB"),
            ("Disk 0", "12 %"),
            ("Disk 1", "1 %"),
            ("Wi-Fi", "\u{2193} 12.4 Mbit/s"),
            ("Ethernet", "Not connected"),
        ]
    );
}

/// The pixel at (x, y) of a picture, 0xAARRGGBB.
fn px_at(img: &oled_ui::harness::Image, x: i32, y: i32) -> u32 {
    img.px[(y as u32 * img.w + x as u32) as usize]
}

/// White at alpha `a` over the black window.
fn grey(a: u32) -> u32 {
    0xFF00_0000 | a << 16 | a << 8 | a
}

#[test]
fn the_chosen_item_is_the_nav_plate_with_no_rim_at_rest() {
    let mut h = open("perf_cpu", PreviewLang::En);
    let img = h.render();
    let r = h.screen().perf().item_rect(0);
    let x = (r.l + r.r) / 2;
    let want = grey(Tokens::oled().color.fill_nav_selected.a);
    assert_eq!(px_at(&img, x, r.t + 3), want, "the chosen item's plate");
    assert_eq!(px_at(&img, x, r.t), want, "no rim while the pointer is elsewhere");
    let other = h.screen().perf().item_rect(1);
    assert_eq!(px_at(&img, x, other.t + 3), grey(0), "the other item has no plate at rest");
}

#[test]
fn copy_data_is_a_plate_button() {
    let mut h = open("perf_cpu", PreviewLang::En);
    let img = h.render();
    let b = h.screen().perf().button_rect();
    let c = Tokens::oled().color;
    assert_eq!(px_at(&img, b.l + 3, (b.t + b.b) / 2), grey(c.fill_control.a), "the control plate at rest");
}

#[test]
fn up_and_down_switch_the_page_at_once() {
    let mut h = open("perf_cpu", PreviewLang::En);
    h.render();
    focus_list(&mut h);
    let node = |i| tasks::ui::perf::PerfState::item_node(i);
    assert_eq!(h.focused(), Some(node(0)), "the chosen item holds the tab stop");
    h.key("Down");
    assert_eq!(h.screen().perf().selected(), Res::Memory);
    assert_eq!(page_res(&h), Some(Res::Memory), "the pane follows with the key");
    assert_eq!(h.focused(), Some(node(1)), "the focus goes with the choice");
    h.key("Down");
    assert_eq!(h.screen().perf().selected(), Res::Disk(0), "the disks come next");
    h.key("End");
    assert_eq!(h.screen().perf().selected(), Res::Net(2));
    h.key("Down");
    assert_eq!(h.screen().perf().selected(), Res::Net(2), "the last item stays");
    h.key("Home");
    h.key("Down");
    h.key("Up");
    assert_eq!(page_res(&h), Some(Res::Cpu));
    h.key("End");
    assert_eq!(h.screen().perf().selected(), Res::Net(2));
    h.key("Home");
    assert_eq!(h.screen().perf().selected(), Res::Cpu);
    let at = centre(h.screen().perf().item_rect(1));
    h.click(at);
    assert_eq!(h.screen().perf().selected(), Res::Memory, "a click chooses too");
}

#[test]
fn the_choice_is_the_resource_not_its_place() {
    // Items appended later (disks, adapters) leave the chosen resource where it is: the choice is the resource itself.
    let mut h = open("perf_memory", PreviewLang::En);
    h.render();
    assert_eq!(h.screen().perf().selected(), Res::Memory);
    assert_eq!(
        h.screen().perf().resources(),
        vec![Res::Cpu, Res::Memory, Res::Disk(0), Res::Disk(1), Res::Net(1), Res::Net(2)]
    );
    h.send(Box::new(InjectCommand(tasks::ui::commands::PAGE_PROCESSES)));
    h.send(Box::new(InjectCommand(tasks::ui::commands::PAGE_PERFORMANCE)));
    h.render();
    assert_eq!(h.screen().perf().selected(), Res::Memory, "the page comes back on the same resource");
}

// ---- the read-out

#[test]
fn the_read_out_keys_move_by_one_ten_and_to_the_ends() {
    let mut h = open("perf_cpu_narrow", PreviewLang::En);
    h.render();
    assert_eq!(h.screen().perf().readout_age(), None);
    focus_chart(&mut h);
    assert_eq!(h.screen().perf().readout_age(), Some(0), "the keyboard focus starts at the newest");
    h.key("Left");
    assert_eq!(h.screen().perf().readout_age(), Some(1));
    h.key("PgUp");
    assert_eq!(h.screen().perf().readout_age(), Some(11));
    h.key("PgDn");
    assert_eq!(h.screen().perf().readout_age(), Some(1));
    h.key("Home");
    assert_eq!(h.screen().perf().readout_age(), Some(59), "Home is the oldest");
    h.key("End");
    assert_eq!(h.screen().perf().readout_age(), Some(0), "End is the newest");
    h.key("Right");
    assert_eq!(h.screen().perf().readout_age(), Some(0), "nothing newer");
    h.key("Left");
    h.key("Esc");
    assert_eq!(h.screen().perf().readout_age(), None, "Esc hides it");
}

#[test]
fn the_read_out_keeps_its_age_while_samples_arrive() {
    let scene = load("perf_cpu_narrow");
    let mut h = open_with(&scene, PreviewLang::En, 96, Tokens::oled());
    h.render();
    focus_chart(&mut h);
    for _ in 0..3 {
        h.key("Left");
    }
    assert_eq!(h.screen().perf().readout_age(), Some(3));
    let mut next = scene.frames().pop().unwrap_or_else(|| panic!("a frame"));
    next.seq += 1;
    h.send(Box::new(tasks::ui::screen::InjectFrame(next)));
    assert_eq!(h.screen().perf().readout_age(), Some(3), "the age is the read-out's, the sample under it moves on");
}

#[test]
fn the_pointer_reads_the_nearest_sample_and_lets_go_off_the_chart() {
    let mut h = open_with(&load("perf_cpu_narrow"), PreviewLang::En, 96, Tokens::oled());
    h.render();
    let plot = h.screen().perf().plot_rect();
    h.hover(PointL { x: (plot.l + plot.r) / 2, y: (plot.t + plot.b) / 2 });
    let age = h.screen().perf().readout_age().expect("a read-out under the pointer");
    assert!((29..=30).contains(&age), "the middle of the plot is the middle of the minute: {age}");
    h.hover(PointL { x: plot.l + 1, y: plot.t + 10 });
    assert_eq!(h.screen().perf().readout_age(), Some(59), "the far left is the oldest sample");
    let list = h.screen().perf().item_rect(0);
    h.hover(centre(list));
    assert_eq!(h.screen().perf().readout_age(), None, "off the chart the read-out goes");
}

#[test]
fn a_read_out_over_an_empty_stretch_shows_nothing() {
    let mut h = open_with(&load("perf_cpu_first_samples"), PreviewLang::En, 96, Tokens::oled());
    let away = centre(h.screen().perf().item_rect(0));
    h.hover(away);
    let rest = h.render();
    let plot = h.screen().perf().plot_rect();
    h.hover(PointL { x: plot.l + 20, y: plot.t + 20 });
    let over_empty = h.render();
    assert!(rest.px == over_empty.px, "only two samples exist, none at the far left: nothing is drawn");
}

#[test]
fn the_chart_says_its_value_to_a_screen_reader() {
    let mut h = open("perf_cpu_narrow", PreviewLang::It);
    h.render();
    let dump = h.a11y_dump();
    assert!(dump.contains("\"CPU\" [focusable] \"34 %, massimo 45 % negli ultimi 60 secondi\""), "{dump}");
    assert!(dump.contains("Processore logico 5: 96 %"), "a processor says its figure");
    let mut en = open("perf_memory_high", PreviewLang::En);
    en.render();
    let dump = en.a11y_dump();
    assert!(dump.contains("\"Memory\" [focusable] \"93 %, peak 93 % over the last 60 seconds\""), "{dump}");
}

// ---- the processors

#[test]
fn eight_columns_from_a_pane_of_900_else_four() {
    let rows = |name: &str| {
        let mut h = open_with(&load(name), PreviewLang::En, 96, Tokens::oled());
        h.render();
        h.screen().perf().grid_rect().h()
    };
    // 54 high, 8 apart: two rows, four rows.
    assert_eq!(rows("perf_cpu"), 54 * 2 + 8, "1,000 px of pane: 8 x 2");
    assert_eq!(rows("perf_cpu_narrow"), 54 * 4 + 8 * 3, "840 px of pane: 4 x 4");
}

#[test]
fn above_64_processors_the_first_64_show_and_the_rest_are_counted() {
    let mut h = open("perf_cpu_many", PreviewLang::En);
    h.render();
    let cores = h.screen().perf().page().and_then(|p| p.cores.as_ref()).expect("the grid");
    assert_eq!(cores.cells.len(), 64);
    assert_eq!(cores.more.as_deref(), Some("and 8 more"));
    assert_eq!(cores.cells[63].label, "P63");
    assert_eq!(cores.busiest, "Busiest: P5, 96 %", "the busiest counts every processor");
}

// ---- who uses

#[test]
fn who_uses_the_cpu_is_ranked_and_a_click_opens_processes_on_its_row() {
    let mut h = open("perf_cpu", PreviewLang::En);
    h.render();
    let rows: Vec<_> = h
        .screen()
        .perf()
        .page()
        .map(|p| p.who.iter().map(|w| (w.name.clone(), w.text.clone())).collect())
        .unwrap_or_default();
    assert_eq!(
        rows,
        [("Prism", "18.2 %"), ("Ember", "12.4 %"), ("dwm", "1.2 %"), ("Orbit", "0.8 %")]
            .map(|(n, v)| (n.to_string(), v.to_string()))
    );
    assert_eq!(h.screen().perf().page().map(|p| p.who[0].frac), Some(1.0), "the bars count against the highest");
    let at = centre(h.screen().perf().who_rect(0));
    h.click(at);
    assert_eq!(h.screen().chrome().page(), Page::Processes, "the click opens Processes");
    let sel = h.screen().table().selection();
    let Selection::Single(key) = sel else { panic!("one row selected: {sel:?}") };
    let grouping = h.screen().parts().grouped.grouping();
    let prism = grouping.groups.iter().find(|g| g.members.first().is_some_and(|m| m.pid == 3000)).expect("a group");
    let want = match prism.key {
        AppKey::Single(p) => proc_key(p),
        other => group_key(other),
    };
    assert_eq!(*key, want, "the row of the app that was clicked");
}

#[test]
fn who_uses_memory_ranks_the_private_working_set() {
    let mut h = open("perf_memory_high", PreviewLang::En);
    h.render();
    let page = h.screen().perf().page().expect("a page");
    let names: Vec<_> = page.who.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, ["Ember", "Quill", "File Explorer", "Prism"]);
    assert_eq!(page.who[0].text, "1.80 GB");
    assert_eq!(page.who_title, "Who is using memory now");
}

#[test]
fn the_keys_of_the_who_list_move_and_open() {
    let mut h = open("perf_cpu", PreviewLang::En);
    h.render();
    let who = tasks::ui::perf::PerfState::who_node;
    // Tab walks list, button, chart, then the who list's tab stop.
    for _ in 0..30 {
        if h.focused() == Some(who(0)) {
            break;
        }
        h.key("Tab");
    }
    assert_eq!(h.focused(), Some(who(0)));
    h.key("Down");
    assert_eq!(h.focused(), Some(who(1)), "Down moves along the rows");
    h.key("Enter");
    assert_eq!(h.screen().chrome().page(), Page::Processes, "Enter opens the row in Processes");
}

#[test]
fn a_short_pane_scrolls_to_the_row_the_keys_reach() {
    let mut h = open_with(&load("perf_cpu_short"), PreviewLang::En, 96, Tokens::oled());
    h.render();
    let who = tasks::ui::perf::PerfState::who_node;
    assert_eq!(h.screen().perf().offset(), 0);
    for _ in 0..30 {
        if h.focused() == Some(who(0)) {
            break;
        }
        h.key("Tab");
    }
    assert_eq!(h.focused(), Some(who(0)), "the rows are tab stops even below the fold");
    for i in 1..4 {
        h.key("Down");
        assert_eq!(h.focused(), Some(who(i)));
    }
    h.render();
    let (_, view) = h.screen().perf().rects();
    let row = h.screen().perf().who_rect(3);
    assert!(h.screen().perf().offset() > 0, "focus scrolls the pane");
    assert!(row.t >= view.t && row.b <= view.b, "the focused row {row:?} is in view {view:?}");
    h.key("Up");
    h.key("Up");
    h.key("Up");
    h.render();
    h.key("PageDown");
    assert!(h.screen().perf().offset() > 0, "Page Down scrolls the pane");
}

/// The short scene in the default window, 640 x 560: a narrow pane that scrolls further.
fn default_window() -> Harness<TasksScreen> {
    let mut scene = load("perf_cpu_short");
    scene.size = [640, 560];
    open_with(&scene, PreviewLang::En, 96, Tokens::oled())
}

/// Wheels the pane down a few px at a time until `cut` holds of the page and its view, which it returns.
fn wheel_until(h: &mut Harness<TasksScreen>, cut: impl Fn(&tasks::ui::perf::PerfState, RectP) -> bool) -> RectP {
    for _ in 0..400 {
        h.render();
        let (_, view) = h.screen().perf().rects();
        if cut(h.screen().perf(), view) {
            return view;
        }
        h.wheel(centre(view), -0.1);
    }
    panic!("the view never cut the part");
}

#[test]
fn a_press_on_the_shown_part_of_a_cut_row_opens_that_row() {
    let mut h = default_window();
    let view = wheel_until(&mut h, |p, v| {
        let r = p.who_rect(3);
        v.b - r.t >= 10 && r.b - v.b >= 5
    });
    let row = h.screen().perf().who_rect(3);
    let pid = h.screen().perf().page().map(|p| p.who[3].pid).expect("four rows");
    let off = h.screen().perf().offset();
    h.click(PointL { x: (row.l + row.r) / 2, y: (row.t + view.b) / 2 });
    assert!(h.screen().perf().offset() > off, "the press scrolls the row whole into view");
    assert_eq!(h.screen().chrome().page(), Page::Processes, "a press on the shown part of {row:?} in {view:?} clicks");
    let sel = h.screen().table().selection();
    let Selection::Single(key) = sel else { panic!("one row selected: {sel:?}") };
    let grouping = h.screen().parts().grouped.grouping();
    let app = grouping.groups.iter().find(|g| g.members.iter().any(|m| m.pid == pid)).expect("a group");
    let want = match app.key {
        AppKey::Single(p) => proc_key(p),
        other => group_key(other),
    };
    assert_eq!(*key, want, "the row that was pressed");
}

#[test]
fn a_press_on_the_shown_part_of_a_cut_button_or_chart_acts_on_it() {
    let mut h = default_window();
    let view = wheel_until(&mut h, |p, v| {
        let b = p.button_rect();
        v.t - b.t >= 4 && b.b - v.t >= 8
    });
    let b = h.screen().perf().button_rect();
    let off = h.screen().perf().offset();
    h.click(PointL { x: (b.l + b.r) / 2, y: (view.t + b.b) / 2 });
    assert!(h.screen().perf().offset() < off, "the press scrolls the button whole into view");
    let text = h.clipboard().text.clone();
    assert!(text.is_some_and(|t| t.starts_with("CPU\r\n")), "a press on the shown part of {b:?} in {view:?} copies");
    let view = wheel_until(&mut h, |p, v| {
        let c = p.plot_rect();
        v.t - c.t >= 10 && c.b - v.t >= 30
    });
    let plot = h.screen().perf().plot_rect();
    let at = PointL { x: (plot.l + plot.r) / 2, y: (view.t + plot.b) / 2 };
    h.hover(at);
    let age = h.screen().perf().readout_age().expect("a read-out under the pointer");
    let off = h.screen().perf().offset();
    h.click(at);
    h.render();
    assert!(h.screen().perf().offset() < off, "the press scrolls the chart whole into view");
    assert_eq!(h.screen().perf().readout_age(), Some(age), "the press keeps the read-out");
    h.hover(at);
    assert_eq!(h.screen().perf().readout_age(), Some(age), "the pointer reads the same sample after the press");
}

// ---- the data copy

#[test]
fn copy_data_puts_the_figures_and_the_facts_on_the_clipboard() {
    let mut h = open("perf_cpu_narrow", PreviewLang::It);
    h.render();
    h.key("Ctrl+C");
    assert_eq!(
        h.clipboard().text.as_deref(),
        Some(
            "CPU\r\nProcessore x86-64 \u{b7} 8 core, 16 processori logici\r\n34 % utilizzo\r\nVelocit\u{e0}: 3,42 GHz\r\nProcessi: 14\r\nThread: 112\r\nHandle: 2.800\r\nAcceso da: 3 g 04:13:55\r\n\r\nProcessore\r\nVelocit\u{e0} di base: 3,00 GHz\r\nCore e processori logici: 8 e 16\r\nSocket: 1\r\nVirtualizzazione: Attiva\r\nCache L1 \u{b7} L2 \u{b7} L3: 0,6 \u{b7} 10 \u{b7} 24 MB\r\n"
        )
    );
    let mut m = open("perf_memory_high", PreviewLang::En);
    m.render();
    m.send(Box::new(InjectCommand(tasks::ui::commands::COPY_PERF_DATA)));
    assert_eq!(
        m.clipboard().text.as_deref(),
        Some("Memory\r\n31.8 GB installed\r\n93 % in use\r\nIn use: 29.6 GB\r\nAvailable: 2.23 GB\r\nCommitted: 21.2 of 36.6 GB\r\n\r\nMemory\r\nTotal: 31.8 GB\r\nCommitted memory limit: 36.6 GB\r\n"),
        "the command and the chord say the same"
    );
}

#[test]
fn the_copy_button_copies() {
    let mut h = open("perf_cpu_narrow", PreviewLang::En);
    h.render();
    let at = centre(h.screen().perf().button_rect());
    h.click(at);
    assert!(h.clipboard().text.as_deref().is_some_and(|t| t.starts_with("CPU\r\n")), "{:?}", h.clipboard().text);
}

#[test]
fn ctrl_c_off_the_page_leaves_the_clipboard_alone() {
    let mut h = open("strip_calm", PreviewLang::En);
    h.render();
    h.key("Ctrl+C");
    assert_eq!(h.clipboard().text, None);
}

// ---- the layout

#[test]
fn the_chart_is_196_high_and_shrinks_to_140_before_the_pane_scrolls() {
    let high = |name: &str| {
        let mut h = open_with(&load(name), PreviewLang::En, 96, Tokens::oled());
        h.render();
        (h.screen().perf().chart_rect().h(), h.screen().perf().offset())
    };
    assert_eq!(high("perf_cpu").0, 196);
    assert_eq!(high("perf_cpu_short").0, 140, "a short window shrinks the chart to its least");
    let mut h = open_with(&load("perf_cpu_short"), PreviewLang::En, 96, Tokens::oled());
    h.render();
    let at = PointL { x: 900, y: 300 };
    h.wheel(at, -3.0);
    assert!(h.screen().perf().offset() > 0, "the pane scrolls as a whole when it is still too tall");
}

// ---- the strip and the sampler

#[test]
fn the_strip_cells_open_the_page_on_their_resource() {
    for (cell, want) in [(0, Res::Cpu), (1, Res::Memory), (2, Res::Disk(0)), (3, Res::Net(1))] {
        let mut h = open("strip_calm", PreviewLang::En);
        h.render();
        let at = centre(h.screen().strip().cell_rect(cell));
        h.click(at);
        assert_eq!(h.screen().chrome().page(), Page::Performance, "cell {cell}");
        assert_eq!(h.screen().perf().selected(), want, "cell {cell}");
    }
}

#[test]
fn the_sampler_needs_follow_the_page_on_and_off() {
    let o = tasks::app::options::TasksOptions::default();
    let mut h = open("strip_calm", PreviewLang::En);
    h.render();
    let need = |h: &Harness<TasksScreen>| control_of(h.screen().control_inputs(), &o, 0).need;
    assert!(need(&h).has(Need::Disks), "Processes with the strip's disk cell reads the disks");
    h.send(Box::new(InjectCommand(tasks::ui::commands::PAGE_PERFORMANCE)));
    h.render();
    assert_eq!(h.screen().control_inputs().page, Page::Performance);
    let on = need(&h);
    assert!(on.has(Need::PerCore) && on.has(Need::CpuFacts), "the processors and the clock while the page shows");
    assert!(on.has(Need::Disks) && on.has(Need::Nics), "the disks and adapters the page lists");
    h.send(Box::new(InjectCommand(tasks::ui::commands::PAGE_DETAILS)));
    h.render();
    let off = need(&h);
    assert!(!off.has(Need::CpuFacts), "left on another page the clock is not read: {off:?}");
}

/// A screen that paints nothing: what a frame costs the harness itself (the picture and its copy), as the gallery's raster
/// bench measures it before it reads a page against frame.raster_4k.
#[test]
fn the_disk_and_network_cells_open_the_busiest_disk_and_the_adapter_with_the_most_traffic() {
    for cell in [2usize, 3] {
        let mut sc = load("strip_calm");
        let sys = sc.sys.as_mut().expect("the scene has a system thread");
        sys.disks[1].active = vec![95.0];
        sys.adapters[1].connected = true;
        sys.adapters[1].rx_mbit = vec![40.0];
        sys.adapters[1].tx_mbit = vec![1.0];
        let mut h = open_with(&sc, PreviewLang::En, 96, Tokens::oled());
        h.render();
        let at = centre(h.screen().strip().cell_rect(cell));
        h.click(at);
        let want = if cell == 2 { Res::Disk(1) } else { Res::Net(2) };
        assert_eq!(h.screen().perf().selected(), want, "cell {cell}");
    }
}

#[test]
fn a_disk_page_and_an_adapter_page_copy_what_they_show() {
    let mut d = open("perf_disk_ssd", PreviewLang::En);
    d.render();
    d.send(Box::new(InjectCommand(tasks::ui::commands::COPY_PERF_DATA)));
    let text = d.clipboard().text.clone().unwrap_or_default();
    let lines: Vec<&str> = text.split("\r\n").collect();
    assert_eq!(
        &lines[..3],
        ["Disk 0 (C:)", "SSD \u{b7} 1.82 TB \u{b7} Samsung SSD 980 PRO 2TB", "12 % active time"],
        "{text}"
    );
    assert!(lines.contains(&"Volumes: C:") && lines.contains(&"Model: Samsung SSD 980 PRO 2TB"), "{text}");
    let mut n = open("perf_net_wifi", PreviewLang::It);
    n.render();
    n.key("Ctrl+C");
    let text = n.clipboard().text.clone().unwrap_or_default();
    let lines: Vec<&str> = text.split("\r\n").collect();
    assert_eq!(&lines[..3], ["Wi-Fi", "Intel(R) Wi-Fi 6E AX211 160MHz", "12,4 Mbit/s ricevuti"], "{text}");
    assert!(
        lines.contains(&"Indirizzo IPv4: 192.0.2.24") && lines.contains(&"Velocit\u{e0} del collegamento: 1,20 Gbit/s"),
        "{text}"
    );
}

#[test]
fn an_adapter_page_has_no_who_list_and_a_disk_page_notes_what_its_list_counts() {
    let mut n = open("perf_net_wifi", PreviewLang::En);
    n.render();
    let p = n.screen().perf();
    assert!(p.page().is_some_and(|pg| pg.who.is_empty() && pg.who_title.is_empty()));
    assert!(p.who_rect(0).is_empty(), "no row to click");
    assert!(p.page().is_some_and(|pg| pg.chart2.is_some()), "received and sent");
    let mut d = open("perf_disk_ssd", PreviewLang::En);
    d.render();
    let pg = d.screen().perf().page().expect("a page");
    assert_eq!(pg.who_note.as_deref(), Some("Process I/O across all disks"));
    assert_eq!(pg.who.len(), 4);
    assert_eq!(pg.threshold, None, "the disk chart has no threshold");
}

struct Empty(oled_ui::command::CommandTable);

impl oled_ui::screen::Screen for Empty {
    fn layout(&mut self, _: &mut oled_ui::cx::LayoutCx, avail: oled_ui::geom::SizeP) -> oled_ui::geom::SizeP {
        avail
    }

    fn paint(&self, _: &mut oled_ui::cx::PaintCx) {}

    fn event(&mut self, _: &mut oled_ui::cx::EventCx, _: &oled_ui::event::Event) -> oled_ui::event::Reply {
        oled_ui::event::Reply::None
    }

    fn commands(&self) -> &oled_ui::command::CommandTable {
        &self.0
    }
}

/// Median and 95th percentile, ms.
fn spread(v: &mut [f64]) -> (f64, f64) {
    v.sort_by(f64::total_cmp);
    (v[v.len() / 2], v[v.len() * 95 / 100])
}

/// Feeds `n` samples of `scene` to a 4K window and times each: the data call (the frame reaching the screen) and the
/// layout and paint of the whole window; the first `WARM` are not counted.
fn sample_costs(scene: &Scene, n: usize) -> (Vec<f64>, Vec<f64>) {
    const WARM: usize = 20;
    let mut h = open_with(scene, PreviewLang::En, 192, Tokens::oled());
    let first = h.render();
    assert_eq!((first.w, first.h), (3840, 2160));
    let mut seq = scene.frames().pop().unwrap_or_else(|| panic!("a frame")).seq;
    let (mut data, mut paint) = (Vec::new(), Vec::new());
    for i in 0..n + WARM {
        seq += 1;
        let again = tasks::engine::frame::Frame { seq, ..scene.frames().pop().unwrap_or_else(|| panic!("a frame")) };
        let t0 = std::time::Instant::now();
        h.send(Box::new(tasks::ui::screen::InjectFrame(again)));
        let t1 = std::time::Instant::now();
        let _ = h.render();
        let t2 = std::time::Instant::now();
        if i >= WARM {
            data.push((t1 - t0).as_secs_f64() * 1000.0);
            paint.push((t2 - t1).as_secs_f64() * 1000.0);
        }
    }
    (data, paint)
}

/// The cost of one sample on the page at 4K: the data call, then the paint of the whole window less the harness's own
/// frame, as the gallery's raster bench reads a page against frame.raster_4k; Processes on the same sample beside it.
/// Printed for the pull request: cargo test --release -p tasks --test golden_perf -- --ignored --nocapture
#[test]
#[ignore = "a timing: run on its own"]
fn one_sample_on_the_page_at_4k() {
    const RUNS: usize = 200;
    let mut empty = Harness::new(
        Empty(oled_ui::command::CommandTable::new()),
        oled_ui::geom::SizeL { w: 1920, h: 1080 },
        192,
        Tokens::oled(),
    );
    let mut base: Vec<f64> = (0..RUNS + 20)
        .map(|_| {
            let t = std::time::Instant::now();
            let _ = empty.render();
            t.elapsed().as_secs_f64() * 1000.0
        })
        .skip(20)
        .collect();
    let base = spread(&mut base).0;
    let cost = |name: &str| {
        let mut scene = load(name);
        scene.size = [1920, 1080];
        let (mut data, mut paint) = sample_costs(&scene, RUNS);
        (spread(&mut data), spread(&mut paint))
    };
    let (d, p) = cost("perf_cpu");
    let (_, pr) = cost("strip_calm");
    println!("4K, the harness's own frame (an empty screen): median {base:.2} ms");
    println!(
        "4K, one sample on Performance: data call median {:.2} ms p95 {:.2} ms; layout and paint median {:.2} ms p95 {:.2} \
         ms, less the empty frame {:.2} ms",
        d.0,
        d.1,
        p.0,
        p.1,
        (p.0 - base).max(0.0)
    );
    println!(
        "4K, the same sample on Processes: layout and paint median {:.2} ms p95 {:.2} ms, less the empty frame {:.2} ms",
        pr.0,
        pr.1,
        (pr.0 - base).max(0.0)
    );
}
