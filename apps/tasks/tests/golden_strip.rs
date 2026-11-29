//! The resource strip's goldens on the kit's matrix and the checks over what it says and does: the mode by height and
//! option, the verdict and its link, the formats, the needs, the samples, the close button.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use oled_sysmon::SysmonError;
use oled_ui::harness::{golden, Harness};
use oled_ui::model::Selection;
use oled_ui::theme::{Corners, HcColors, Preset, SysOverlay, ThemeSpec, Tokens};
use oled_ui::{PointL, UiLang};
use tasks::app::args::PreviewLang;
use tasks::app::exec::RecordingExecutor;
use tasks::app::launch::RecordingLauncher;
use tasks::app::options::StripMode;
use tasks::app::sampling::{control_of, ControlInputs};
use tasks::engine::need::Need;
use tasks::model::group::AppKey;
use tasks::model::view::{ColumnId, Page};
use tasks::ui::commands::{STRIP_AUTO, STRIP_LINE, STRIP_OFF};
use tasks::ui::rows::{group_key, proc_key};
use tasks::ui::scene::{self, Scene};
use tasks::ui::screen::{InjectCommand, InjectFrame, TasksScreen};
use tasks::ui::strip::{LinkAct, Mode};

const SCENES: [&str; 8] = [
    "strip_calm",
    "strip_hung",
    "strip_memory",
    "strip_line",
    "strip_closed",
    "strip_cell_hover",
    "strip_close_visible",
    "strip_first_samples",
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

fn command(h: &mut Harness<TasksScreen>, id: oled_ui::CommandId) {
    h.send(Box::new(InjectCommand(id)));
    h.render();
}

fn centre(r: oled_ui::RectP) -> PointL {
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
fn golden_strip_every_scene_matches() {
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

/// Writes the scenes' pictures where STRIP_SHOTS says (a person looks at them; nothing compares them).
#[test]
#[ignore = "writes pictures for a person to look at: STRIP_SHOTS=<folder>"]
fn strip_shots() {
    let Ok(dir) = std::env::var("STRIP_SHOTS") else { return };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    for name in SCENES.iter().chain(["strip_line_hung"].iter()) {
        for (lang, tag) in [(PreviewLang::En, "en"), (PreviewLang::It, "it")] {
            let mut h = open_with(&load(name), lang, 96, Tokens::oled());
            h.render().write_png(&dir.join(format!("{name}-{tag}.png"))).unwrap_or_else(|e| panic!("{e}"));
        }
    }
}

// ---- the mode

#[test]
fn the_mode_follows_the_height_and_the_option() {
    let mut h = open("strip_calm", PreviewLang::En);
    h.render();
    assert_eq!(h.screen().strip().mode(), Mode::Full);
    assert_eq!(h.screen().strip().rect().h(), 76, "Full is 76 px");
    let table_full = h.screen().table().viewport().t;
    command(&mut h, STRIP_LINE);
    assert_eq!(h.screen().strip().mode(), Mode::Line);
    assert_eq!(h.screen().strip().rect().h(), 32);
    assert_eq!(h.screen().table().viewport().t, table_full - 44, "the list takes the 44 px the strip gave back");
    command(&mut h, STRIP_OFF);
    assert_eq!(h.screen().strip().mode(), Mode::Closed);
    assert!(h.screen().strip().rect().is_empty(), "Closed reserves nothing");
    assert_eq!(h.screen().table().viewport().t, table_full - 76);
    command(&mut h, STRIP_AUTO);
    assert_eq!(h.screen().strip().mode(), Mode::Full, "Automatic at 800 px is Full again");
    assert_eq!(h.screen().table().viewport().t, table_full);

    let mut line = open("strip_line", PreviewLang::En);
    line.render();
    assert_eq!(line.screen().strip().mode(), Mode::Line, "Automatic under 640 px is Line");
}

#[test]
fn six_hundred_and_forty_is_the_first_full_height() {
    for (height, mode) in [(639, Mode::Line), (640, Mode::Full)] {
        let mut s = load("strip_calm");
        s.size = [1280, height];
        let mut h = open_with(&s, PreviewLang::En, 96, Tokens::oled());
        h.render();
        assert_eq!(h.screen().strip().mode(), mode, "{height}");
    }
}

#[test]
fn the_line_is_one_row_with_the_four_values() {
    let mut h = open("strip_line", PreviewLang::En);
    h.render();
    let s = h.screen().strip();
    assert_eq!(s.cell_value(0), "34 %");
    assert_eq!(s.cell_value(1), "58 %");
    assert_eq!(s.cell_value(2), "12 %");
    assert!(s.cell_value(3).starts_with('\u{2193}'), "{}", s.cell_value(3));
}

// ---- the verdict

/// A point on the text of the verdict's link (the rect is wider than the text).
fn on_link(h: &Harness<TasksScreen>) -> PointL {
    let r = h.screen().strip().link_rect();
    PointL { x: r.l + 6, y: (r.t + r.b) / 2 }
}

fn lines(h: &Harness<TasksScreen>) -> (String, String, String) {
    let (a, b, c) = h.screen().strip().verdict_lines();
    (a.to_string(), b.to_string(), c.to_string())
}

#[test]
fn the_verdict_says_what_the_first_rule_that_matches_says() {
    let mut h = open("strip_hung", PreviewLang::En);
    h.render();
    assert_eq!(
        lines(&h),
        ("Quill isn't responding".into(), "For 42 seconds. The rest is normal.".into(), "Show the row".into())
    );
    let mut h = open("strip_hung", PreviewLang::It);
    h.render();
    assert_eq!(
        lines(&h),
        ("Quill non risponde".into(), "Da 42 secondi. Il resto \u{e8} nella norma.".into(), "Mostra la riga".into())
    );
    let mut h = open("strip_memory", PreviewLang::It);
    h.render();
    assert_eq!(
        lines(&h),
        (
            "Memoria quasi piena".into(),
            "In uso il 93 %. Chiudi ci\u{f2} che non ti serve.".into(),
            "Mostra chi la usa".into()
        )
    );
    let mut h = open("strip_calm", PreviewLang::It);
    h.render();
    let (a, b, c) = lines(&h);
    assert_eq!((a.as_str(), c.as_str()), ("Tutto nella norma", "Mostra la riga"));
    assert_eq!(b, "Il pi\u{f9} attivo: Prism, 18 % di CPU");
    assert_eq!(h.screen().strip().link_act(), Some(LinkAct::Row(3000)));
}

#[test]
fn an_app_that_does_not_respond_beats_full_memory() {
    let mut s = load("strip_memory");
    for w in &mut s.windows {
        if w.pid == 5000 {
            w.hung = true;
        }
    }
    s.hung_s = 7;
    let mut h = open_with(&s, PreviewLang::En, 96, Tokens::oled());
    h.render();
    assert_eq!(h.screen().strip().verdict_lines().0, "Quill isn't responding");
}

#[test]
fn two_apps_that_do_not_respond_are_named() {
    let mut s = load("strip_hung");
    for w in &mut s.windows {
        if w.pid == 4000 {
            w.hung = true;
        }
    }
    let mut h = open_with(&s, PreviewLang::It, 96, Tokens::oled());
    h.render();
    let (a, b, _) = lines(&h);
    assert_eq!(a, "2 app non rispondono");
    assert_eq!(b, "Orbit, Quill");
}

#[test]
fn the_age_of_a_hung_app_grows_with_the_clock() {
    let scene = load("strip_hung");
    let mut h = open_with(&scene, PreviewLang::En, 96, Tokens::oled());
    h.advance(3000);
    let mut next = scene.frames().pop().unwrap_or_else(|| panic!("a frame"));
    next.seq += 1;
    h.send(Box::new(InjectFrame(next)));
    assert_eq!(h.screen().strip().verdict_lines().1, "For 45 seconds. The rest is normal.");
}

#[test]
fn nothing_is_said_about_the_busiest_before_it_is_measured() {
    let mut h = open("strip_first_samples", PreviewLang::En);
    h.render();
    assert_eq!(h.screen().strip().verdict_lines().0, "All normal");
    assert_eq!(h.screen().strip().verdict_lines().2, "", "no row to show yet");
}

// ---- the link

#[test]
fn the_link_of_a_hung_app_selects_its_row() {
    let mut h = open("strip_hung", PreviewLang::En);
    h.render();
    let at = on_link(&h);
    h.click(at);
    let sel = h.screen().table().selection();
    let Selection::Single(key) = sel else { panic!("one row selected: {sel:?}") };
    let grouping = h.screen().parts().grouped.grouping();
    let quill = grouping.groups.iter().find(|g| g.members.first().is_some_and(|m| m.pid == 5000)).expect("a group");
    let want = match quill.key {
        AppKey::Single(p) => proc_key(p),
        other => group_key(other),
    };
    assert_eq!(*key, want, "the row of the app that does not respond");
}

#[test]
fn the_link_of_full_memory_sorts_by_memory() {
    let mut h = open("strip_memory", PreviewLang::En);
    h.render();
    assert_ne!(h.screen().view().sort().column, ColumnId::Memory, "the scene sorts by CPU");
    let at = on_link(&h);
    h.click(at);
    let sort = h.screen().view().sort();
    assert_eq!((sort.column, sort.descending), (ColumnId::Memory, true));
}

// ---- the cells

#[test]
fn the_cells_read_in_both_number_formats() {
    let mut en = open("strip_calm", PreviewLang::En);
    en.render();
    let s = en.screen().strip();
    assert_eq!(s.cell_value(0), "34 %");
    assert_eq!(s.cell_detail(0), "3.42 GHz");
    assert!(s.cell_detail(1).contains(" of ") && s.cell_detail(1).ends_with("GB"), "{}", s.cell_detail(1));
    assert_eq!(s.cell_value(3), "\u{2193} 12.4 Mbit/s");
    assert_eq!(s.cell_detail(3), "\u{2191} 1.10 Mbit/s");
    let mut it = open("strip_calm", PreviewLang::It);
    it.render();
    let s = it.screen().strip();
    assert_eq!(s.cell_detail(0), "3,42 GHz");
    assert!(s.cell_detail(1).contains(" di ") && s.cell_detail(1).contains(','), "{}", s.cell_detail(1));
    assert_eq!(s.cell_value(3), "\u{2193} 12,4 Mbit/s");
    assert!(s.cell_detail(2).starts_with("48,") && s.cell_detail(2).ends_with(" MB/s"), "{}", s.cell_detail(2));
}

#[test]
fn the_cells_show_dashes_and_no_spark_before_two_samples() {
    let mut h = open("strip_first_samples", PreviewLang::En);
    h.render();
    let s = h.screen().strip();
    for i in 0..4 {
        assert_eq!(s.cell_value(i), "\u{2014}", "cell {i}");
    }
    assert!(s.cell_values(2).is_empty() && s.cell_values(3).is_empty());
}

#[test]
fn the_sparks_hold_sixty_samples_of_the_story() {
    let mut h = open("strip_calm", PreviewLang::En);
    h.render();
    let s = h.screen().strip();
    assert_eq!(s.cell_values(0).len(), 60);
    assert_eq!(s.cell_values(0).last().copied(), Some(34.0));
    assert_eq!(s.cell_values(2).last().copied(), Some(12.0), "the busiest disk's active time");
    assert_eq!(s.history().pushes(), 61, "one sample per good frame");
}

#[test]
fn an_error_frame_and_a_repeat_add_no_sample() {
    let scene = load("strip_calm");
    let mut h = open_with(&scene, PreviewLang::En, 96, Tokens::oled());
    let before = h.screen().strip().history().pushes();
    let mut err = scene.frames().remove(1);
    err.error = Some(SysmonError::Status(-1073741820));
    err.seq = 1000;
    h.send(Box::new(InjectFrame(err)));
    assert_eq!(h.screen().strip().history().pushes(), before, "a failed snapshot is not a sample");
    h.send(Box::new(InjectFrame(scene.frames().pop().unwrap_or_else(|| panic!("a frame")))));
    assert_eq!(h.screen().strip().history().pushes(), before, "the same sequence number is not a second sample");
}

#[test]
fn the_cells_are_buttons_that_open_performance() {
    let mut h = open("strip_calm", PreviewLang::En);
    h.render();
    assert!(h.screen().strip().clickable());
    assert!(h.a11y_dump().contains("Button \"Memory, 58 %"), "the cells are named buttons: {}", h.a11y_dump());
    let mut h = open("strip_cell_hover", PreviewLang::It);
    h.render();
    assert!(h.screen().strip().clickable());
    assert!(h.a11y_dump().contains("Button \"Memoria, 58 %"), "{}", h.a11y_dump());
    assert_eq!(h.screen().strip().cell_tip(UiLang::IT, 1), "Apri Prestazioni: Memoria  Ctrl+2");
    let mut en = open("strip_cell_hover", PreviewLang::En);
    en.render();
    assert_eq!(en.screen().strip().cell_tip(UiLang::EN, 3), "Open Performance: Network  Ctrl+2");
    // A click on a cell opens the page.
    let at = centre(h.screen().strip().cell_rect(1));
    h.click(at);
    assert_eq!(h.screen().chrome().page(), Page::Performance);
}

// ---- the needs

#[test]
fn the_sampler_reads_only_what_the_shown_cells_need() {
    let mut h = open("strip_calm", PreviewLang::En);
    h.render();
    let options = h.screen().deps().options.get();
    let need = |h: &Harness<TasksScreen>| {
        let i: ControlInputs = *h.screen().control_inputs();
        control_of(&i, &options, 0).need
    };
    let full = need(&h);
    assert!(full.has(Need::Disks) && full.has(Need::Nics) && full.has(Need::CpuFacts), "Full shows all four");
    command(&mut h, STRIP_LINE);
    let line = need(&h);
    assert!(line.has(Need::Disks) && line.has(Need::Nics), "Line shows Disco and Rete");
    assert!(!line.has(Need::CpuFacts), "the speed shows only in Full");
    command(&mut h, STRIP_OFF);
    let off = need(&h);
    assert!(!off.has(Need::Disks) && !off.has(Need::Nics) && !off.has(Need::CpuFacts), "Closed reads nothing");
    assert_eq!(h.screen().deps().options.get().resource_strip, StripMode::Off);
}

// ---- the close button

#[test]
fn the_close_button_shows_over_the_strip_and_hides_away_from_it() {
    let mut h = open("strip_calm", PreviewLang::En);
    h.render();
    assert!(!h.screen().strip().close_visible());
    let r = h.screen().strip().rect();
    h.hover(PointL { x: r.l + 330, y: r.t + 40 });
    h.render();
    assert!(h.screen().strip().close_visible(), "the pointer is over the strip");
    let below = h.screen().table().viewport();
    h.hover(centre(below));
    h.render();
    assert!(!h.screen().strip().close_visible(), "the pointer left it");
}

#[test]
fn the_close_button_hides_the_strip() {
    let mut h = open("strip_calm", PreviewLang::En);
    h.render();
    let r = h.screen().strip().rect();
    h.hover(PointL { x: r.r - 40, y: r.t + 40 });
    h.render();
    assert!(h.screen().strip().close_visible());
    h.click(PointL { x: r.r - 8 - 12, y: r.t + 8 + 12 });
    h.render();
    assert_eq!(h.screen().deps().options.get().resource_strip, StripMode::Off);
    assert_eq!(h.screen().strip().mode(), Mode::Closed);
}

#[test]
fn the_focus_in_the_strip_shows_the_close_button() {
    let mut h = open("strip_calm", PreviewLang::En);
    h.render();
    // F6 from the list: the left bar, the page head, the strip.
    h.key("F6");
    h.key("F6");
    h.key("F6");
    h.render();
    assert!(h.screen().strip().close_visible(), "the link has the focus: {:?}", h.focused());
}

#[test]
fn the_language_does_not_change_the_samples() {
    let mut en = open("strip_calm", PreviewLang::En);
    let mut it = open("strip_calm", PreviewLang::It);
    en.render();
    it.render();
    assert_eq!(en.screen().strip().cell_values(0), it.screen().strip().cell_values(0));
    let _ = UiLang::EN;
}