//! The Performance page at small windows: the goldens of the fit scenes on the kit's matrix, and the checks that the head,
//! the figures, the processors, the lower row and the resource list fit the window.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use oled_ui::harness::{golden, Harness};
use oled_ui::theme::{Corners, HcColors, Preset, SysOverlay, ThemeSpec, Tokens};
use oled_ui::{PointL, RectP};
use tasks::app::args::PreviewLang;
use tasks::app::exec::RecordingExecutor;
use tasks::app::launch::RecordingLauncher;
use tasks::ui::perf::data::Res;
use tasks::ui::scene::{self, Scene};
use tasks::ui::screen::TasksScreen;

const SCENES: [&str; 7] = [
    "perf_fit_cpu_640x560",
    "perf_fit_memory_640x560",
    "perf_fit_disk_640x560",
    "perf_fit_cpu_520x400",
    "perf_fit_memory_520x400",
    "perf_fit_disk_520x400",
    "perf_fit_cpu_760x700",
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

fn meets(a: RectP, b: RectP) -> bool {
    !a.intersect(b).is_empty()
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

/// The kit's matrix: 11 cells.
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
    v
}

#[test]
fn golden_perf_fit_every_scene_matches() {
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

/// Writes the scenes' pictures where PERF_FIT_SHOTS says (a person looks at them; nothing compares them).
#[test]
#[ignore = "writes pictures for a person to look at: PERF_FIT_SHOTS=<folder>"]
fn perf_fit_shots() {
    let Ok(dir) = std::env::var("PERF_FIT_SHOTS") else { return };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    for name in SCENES {
        for (lang, tag, dpi, theme) in [
            (PreviewLang::En, "en", 96, Theme::Oled),
            (PreviewLang::It, "it", 144, Theme::Oled),
            (PreviewLang::Pseudo, "pseudo", 144, Theme::Oled),
            (PreviewLang::En, "hc", 96, Theme::HighContrast),
        ] {
            let c = Cell { lang, dpi, theme };
            let mut h = open_with(&load(name), c.lang, c.dpi, c.tokens());
            h.render().write_png(&dir.join(format!("{name}-{tag}.png"))).unwrap_or_else(|e| panic!("{e}"));
        }
    }
}

/// Every language and scale the checks run on.
const CHECKS: [(PreviewLang, u32); 5] = [
    (PreviewLang::En, 96),
    (PreviewLang::It, 96),
    (PreviewLang::Pseudo, 96),
    (PreviewLang::En, 144),
    (PreviewLang::It, 192),
];

#[test]
fn the_title_never_meets_the_copy_button_or_the_spec_line() {
    for name in SCENES {
        for (lang, dpi) in CHECKS {
            let mut h = open_with(&load(name), lang, dpi, Tokens::oled());
            h.render();
            let p = h.screen().perf();
            let (title, spec, button) = (p.head_title_rect(), p.head_spec_rect(), p.button_rect());
            let at = format!("{name} {dpi}");
            assert!(!title.is_empty() && !button.is_empty(), "{at}");
            assert!(!meets(title, button), "{at}: the title meets the button: {title:?} {button:?}");
            assert!(!spec.is_empty() || p.page().is_some_and(|pg| !pg.spec.is_empty()), "{at}");
            if !spec.is_empty() {
                assert!(!meets(spec, button) && !meets(spec, title), "{at}: the spec line meets {spec:?}");
            }
            let view = p.rects().1;
            assert!(button.l >= view.l && button.r <= view.r, "{at}: the button is inside the pane");
        }
    }
}

#[test]
fn the_spec_line_yields_before_the_title() {
    // A window wide enough for everything keeps both whole; the smallest has dropped the spec line, not the title.
    let mut h = open("perf_cpu", PreviewLang::En);
    h.render();
    let p = h.screen().perf();
    assert!(!p.head_spec_rect().is_empty(), "the spec line shows when it fits");
    let mut s = open("perf_fit_cpu_520x400", PreviewLang::En);
    s.render();
    let p = s.screen().perf();
    assert!(p.head_spec_rect().is_empty(), "the spec line is gone before the title is cut");
    assert!(p.head_title_rect().w() > 0);
}

#[test]
fn at_640x560_every_stat_has_a_rect_inside_the_pane() {
    for name in ["perf_fit_cpu_640x560", "perf_fit_memory_640x560", "perf_fit_disk_640x560"] {
        for (lang, dpi) in CHECKS {
            let mut h = open_with(&load(name), lang, dpi, Tokens::oled());
            h.render();
            let p = h.screen().perf();
            let view = p.rects().1;
            let want = p.page().map_or(0, |pg| pg.stats.len());
            assert!(want >= 3, "{name}: the page has stats");
            let got = p.stat_rects();
            assert_eq!(got.len(), want, "{name} {dpi}: no stat is dropped");
            for (label, value) in got {
                for r in [label, value] {
                    assert!(!r.is_empty(), "{name} {dpi}");
                    assert!(r.l >= view.l && r.r <= view.r && r.t >= view.t, "{name} {dpi}: {r:?} outside {view:?}");
                }
                assert!(label.b <= value.t + 1, "{name} {dpi}: the label sits over the value");
            }
            // Two stats never overlap.
            for (i, a) in got.iter().enumerate() {
                for b in &got[i + 1..] {
                    assert!(!meets(a.0, b.0) && !meets(a.1, b.1), "{name} {dpi}: stats overlap");
                }
            }
        }
    }
}

#[test]
fn stats_that_do_not_fit_the_row_wrap_left_aligned_under_the_first() {
    let mut h = open("perf_fit_cpu_640x560", PreviewLang::En);
    h.render();
    let got = h.screen().perf().stat_rects().to_vec();
    assert_eq!(got.len(), 5);
    let first = got[0].0;
    let wrapped: Vec<_> = got.iter().filter(|s| s.0.t > first.t).collect();
    assert!(!wrapped.is_empty(), "this pane is too narrow for the five stats on one row");
    assert_eq!(wrapped[0].0.l, first.l, "the second row starts under the first stat");
    assert_eq!(wrapped[0].0.t - first.t, 44, "rows of 36 and 8 apart");
}

#[test]
fn every_processor_label_is_clear_of_its_value() {
    for name in ["perf_fit_cpu_640x560", "perf_fit_cpu_520x400", "perf_fit_cpu_760x700"] {
        for (lang, dpi) in CHECKS {
            let mut h = open_with(&load(name), lang, dpi, Tokens::oled());
            h.render();
            let p = h.screen().perf();
            let cells = p.core_cell_rects();
            assert_eq!(cells.len(), 16, "{name}");
            for (i, (label, value)) in cells.iter().enumerate() {
                assert!(!meets(*label, *value), "{name} {dpi} cell {i}: {label:?} meets {value:?}");
            }
        }
    }
}

#[test]
fn narrow_panes_put_the_processors_in_two_columns_and_wide_ones_in_four() {
    let cols = |name: &str| {
        let mut h = open(name, PreviewLang::En);
        h.render();
        let p = h.screen().perf();
        let g = p.grid_rect();
        let first = p.core_cell_rects()[0].0;
        let second_row = p.core_cell_rects().iter().position(|c| c.0.t > first.t).unwrap_or(0);
        assert!(g.w() > 0);
        second_row
    };
    assert_eq!(cols("perf_fit_cpu_520x400"), 2, "2 columns under 72 px a cell");
    assert_eq!(cols("perf_fit_cpu_760x700"), 4, "4 columns when the cells are wide enough");
}

#[test]
fn the_list_never_reaches_the_status_line() {
    for name in SCENES {
        for (lang, dpi) in CHECKS {
            let mut h = open_with(&load(name), lang, dpi, Tokens::oled());
            let img = h.render();
            let p = h.screen().perf();
            let (list, view) = p.rects();
            assert_eq!(list.b, view.b, "{name}: the list and the pane end together");
            assert!(list.b < img.h as i32, "{name}: there is a status line below the list");
            let status = 28 * dpi as i32 / 96;
            assert_eq!(list.b + status, img.h as i32, "{name} {dpi}: the list stops above the status line");
            let mut painted = 0;
            for i in 0..p.items().len() {
                let r = p.item_rect(i).intersect(list);
                if !r.is_empty() {
                    painted += 1;
                    assert!(r.b <= list.b && r.t >= list.t, "{name} {dpi} item {i}");
                }
            }
            assert!(painted >= 1, "{name} {dpi}");
        }
    }
}

#[test]
fn the_list_scrolls_by_wheel_and_keys_keep_the_item_in_view() {
    let mut h = open("perf_fit_cpu_520x400", PreviewLang::En);
    h.render();
    let n = h.screen().perf().items().len();
    let list = h.screen().perf().rects().0;
    let last = h.screen().perf().item_rect(n - 1);
    assert!(last.b > list.b, "the last item does not fit at 520x400");
    assert_eq!(h.screen().perf().list_offset(), 0);
    let at = PointL { x: list.l + 20, y: list.t + 40 };
    h.wheel(at, -3.0);
    assert!(h.screen().perf().list_offset() > 0, "the wheel scrolls the list");
    assert_eq!(h.screen().perf().offset(), 0, "and not the pane");
    h.wheel(at, -30.0);
    let last = h.screen().perf().item_rect(n - 1);
    assert!(last.b <= list.b, "scrolled to the end the last item shows whole: {last:?} {list:?}");
    h.wheel(at, 30.0);
    assert_eq!(h.screen().perf().list_offset(), 0);
    // Keys: the list follows the chosen item both ways.
    for _ in 0..6 {
        if h.focused().map(|f| f.owner()) == Some(tasks::ui::perf::LIST) {
            break;
        }
        h.key("F6");
    }
    for _ in 0..n {
        h.key("Down");
        let p = h.screen().perf();
        let i = p.items().iter().position(|it| it.res == p.selected()).unwrap_or(0);
        let r = p.item_rect(i);
        assert!(r.t >= list.t && r.b <= list.b, "item {i} is in view: {r:?} in {list:?}");
    }
    assert_eq!(h.screen().perf().selected(), h.screen().perf().items()[n - 1].res);
    for _ in 0..n {
        h.key("Up");
        let p = h.screen().perf();
        let i = p.items().iter().position(|it| it.res == p.selected()).unwrap_or(0);
        let r = p.item_rect(i);
        assert!(r.t >= list.t && r.b <= list.b, "item {i} is in view: {r:?} in {list:?}");
    }
    assert_eq!(h.screen().perf().selected(), Res::Cpu);
}

#[test]
fn a_pane_under_420_gives_the_list_200_and_drops_the_small_charts() {
    for (name, compact) in [
        ("perf_fit_cpu_520x400", true),
        ("perf_fit_cpu_640x560", true),
        ("perf_fit_cpu_760x700", true),
        ("perf_cpu", false),
    ] {
        let mut h = open(name, PreviewLang::En);
        h.render();
        let p = h.screen().perf();
        let (list, view) = p.rects();
        assert_eq!(p.list_compact(), compact, "{name}");
        assert_eq!(list.w(), if compact { 200 } else { 256 }, "{name}");
        assert!(compact || view.w() >= 420, "{name}");
        assert_eq!(p.item_rect(0).h(), 68, "{name}: same height");
    }
}

#[test]
fn below_a_600_pane_the_facts_sit_under_the_who_list_at_full_width() {
    for name in ["perf_fit_cpu_640x560", "perf_fit_cpu_520x400", "perf_fit_disk_640x560", "perf_fit_memory_640x560"] {
        let mut h = open(name, PreviewLang::En);
        h.render();
        let p = h.screen().perf();
        let last = p.who_rect(p.page().map_or(1, |pg| pg.who.len()) - 1);
        let (who, facts) = (p.who_title_rect(), p.facts_title_rect());
        assert!(!last.is_empty(), "{name}");
        assert!(facts.t >= last.b + 18, "{name}: the facts start a gap under the last row: {facts:?} {last:?}");
        assert_eq!(facts.l, who.l, "{name}");
        assert_eq!(facts.r, who.r.max(facts.r), "{name}");
        assert!(who.w() >= p.rects().1.w() - 2 * 24 - 2, "{name}: the who-list is the pane's full width");
    }
    let mut h = open("perf_cpu", PreviewLang::En);
    h.render();
    let p = h.screen().perf();
    assert!(p.facts_title_rect().l > p.who_title_rect().r, "a wide pane keeps the two columns side by side");
}
