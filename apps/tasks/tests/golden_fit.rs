//! The page head and the resource strip at every window width: their goldens (the kit's matrix) and the checks that
//! the title and every value are shown whole, nothing overlaps, and the search is an icon where the field has no room.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use oled_ui::geom::PointL;
use oled_ui::harness::{golden, Harness};
use oled_ui::theme::{Corners, HcColors, Preset, SysOverlay, ThemeSpec, Tokens};
use oled_ui::UiLang;
use tasks::app::args::PreviewLang;
use tasks::app::exec::RecordingExecutor;
use tasks::app::launch::RecordingLauncher;
use tasks::ui::chrome::SEARCH;
use tasks::ui::scene::{self, Scene};
use tasks::ui::screen::{TasksScreen, TABLE};
use tasks::ui::strip::Mode;

const SCENES: [&str; 6] =
    ["fit_520x400", "fit_640x560", "fit_760x700", "fit_800x560", "fit_1100x720", "fit_520x400_query"];

const HC_BLACK: HcColors = HcColors {
    window: (0, 0, 0),
    window_text: (255, 255, 255),
    highlight: (26, 235, 255),
    highlight_text: (0, 0, 0),
    gray_text: (63, 242, 63),
};

fn load(name: &str) -> Scene {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes").join(format!("{name}.json"));
    Scene::load(&path).unwrap_or_else(|e| panic!("{e}"))
}

fn open_with(scene: &Scene, lang: PreviewLang, dpi: u32, tokens: Tokens) -> Harness<TasksScreen> {
    let launcher = Arc::new(RecordingLauncher::default());
    let exec = Arc::new(RecordingExecutor::default());
    scene::open_with(scene, lang, dpi, tokens, launcher, exec).unwrap_or_else(|e| panic!("{e}"))
}

fn open(name: &str, lang: PreviewLang, dpi: u32) -> Harness<TasksScreen> {
    let mut h = open_with(&load(name), lang, dpi, Tokens::oled());
    h.render();
    h
}

fn owner(h: &Harness<TasksScreen>) -> Option<oled_ui::WidgetId> {
    h.focused().map(|n| n.owner())
}

fn centre(r: oled_ui::RectP) -> PointL {
    PointL { x: (r.l + r.r) / 2, y: (r.t + r.b) / 2 }
}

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

/// English and Italian at four DPIs, the pseudo-locale, the contrast look and high contrast at 144.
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
fn golden_fit_every_scene_matches() {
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

/// Writes the scenes' pictures where FIT_SHOTS says (a person looks at them; nothing compares them).
#[test]
#[ignore = "writes pictures for a person to look at: FIT_SHOTS=<folder>"]
fn fit_shots() {
    let Ok(dir) = std::env::var("FIT_SHOTS") else { return };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    for name in SCENES {
        for (lang, tag) in [(PreviewLang::En, "en"), (PreviewLang::It, "it")] {
            for dpi in [96, 144] {
                let mut h = open_with(&load(name), lang, dpi, Tokens::oled());
                h.render().write_png(&dir.join(format!("{name}-{tag}-{dpi}.png"))).unwrap_or_else(|e| panic!("{e}"));
            }
        }
    }
}

// ---- the head

#[test]
fn the_title_keeps_its_whole_width_and_nothing_overlaps() {
    for name in SCENES {
        // The pseudo-locale stretches every word past what a 520 px head can hold: it is for the goldens.
        for lang in [PreviewLang::En, PreviewLang::It] {
            for dpi in [96, 120, 144, 192] {
                let h = open(name, lang, dpi);
                let head = h.screen().chrome().head();
                let pad = dpi as i32 * 20 / 96;
                let (title, measured) = head.title();
                let open_over = head.search_icon().1;
                if open_over {
                    assert!(title.is_empty(), "{name}: the open field covers the title");
                } else {
                    assert_eq!(title.w(), measured, "{name} {dpi}: the title is never cut");
                }
                let kids = head.children();
                for (n, r) in &kids {
                    assert!(r.l >= head.rect().l + pad, "{name} {dpi}: {n} lies left of the padding: {r:?}");
                }
                for (i, (a, ra)) in kids.iter().enumerate() {
                    for (b, rb) in &kids[i + 1..] {
                        let apart = ra.r <= rb.l || rb.r <= ra.l || ra.b <= rb.t || rb.b <= ra.t;
                        assert!(apart, "{name} {dpi}: {a} {ra:?} overlaps {b} {rb:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn the_search_is_an_icon_where_the_field_has_no_room() {
    let h = open("fit_520x400", PreviewLang::En, 96);
    let head = h.screen().chrome().head();
    assert_eq!(head.search_icon(), (true, false));
    assert_eq!((head.icon_rect().w(), head.icon_rect().h()), (32, 32));
    let dump = h.a11y_dump();
    assert!(dump.contains("Search"), "the icon is named:\n{dump}");
    let wide = open("fit_1100x720", PreviewLang::En, 96);
    assert_eq!(wide.screen().chrome().head().search_icon(), (false, false), "the field shows where it fits");
    assert_eq!(wide.screen().chrome().head().field_rect().w(), 200, "the pane is under 1000 px");
}

#[test]
fn the_field_narrows_before_it_becomes_an_icon() {
    let h = open("fit_760x700", PreviewLang::It, 96);
    let head = h.screen().chrome().head();
    let w = head.field_rect().w();
    assert!((160..=200).contains(&w) || head.search_icon().0, "the field is 200 down to 160: {w}");
}

#[test]
fn ctrl_f_and_the_slash_open_the_field_over_the_head() {
    for opener in ["Ctrl+F", "/"] {
        let mut h = open("fit_520x400", PreviewLang::En, 96);
        if opener == "/" {
            for _ in 0..16 {
                if owner(&h) == Some(TABLE) {
                    break;
                }
                h.key("Tab");
            }
            assert_eq!(owner(&h), Some(TABLE), "the list holds the keyboard");
            h.type_text("/");
        } else {
            h.key(opener);
        }
        h.render();
        assert_eq!(owner(&h), Some(SEARCH), "{opener}");
        let head = h.screen().chrome().head();
        assert_eq!(head.search_icon(), (true, true), "{opener}");
        assert!(head.title().0.is_empty() && head.count_rect().is_empty(), "the title and count give way");
        h.key("Esc");
        h.key("Esc");
        h.render();
        assert_eq!(h.screen().chrome().head().search_icon(), (true, false), "{opener}: Esc closes the empty field");
        h.assert_named();
    }
}

#[test]
fn the_icon_opens_the_field() {
    let mut h = open("fit_520x400", PreviewLang::En, 96);
    let at = centre(h.screen().chrome().head().icon_rect());
    h.click(at);
    h.render();
    assert_eq!(owner(&h), Some(SEARCH));
    assert_eq!(h.screen().chrome().head().search_icon(), (true, true));
}

#[test]
fn a_field_that_holds_a_query_stays_open() {
    let mut h = open("fit_520x400_query", PreviewLang::En, 96);
    assert_eq!(h.screen().chrome().query(), "orbit");
    assert_eq!(h.screen().chrome().head().search_icon(), (true, true));
    h.key("Tab");
    h.render();
    assert_eq!(h.screen().chrome().head().search_icon(), (true, true), "focus left, the query stands: still open");
    h.key("Ctrl+F");
    h.key("Esc");
    h.key("Esc");
    h.key("Esc");
    h.render();
    assert_eq!(h.screen().chrome().query(), "");
    assert_eq!(h.screen().chrome().head().search_icon(), (true, false), "cleared and left: closed");
}

// ---- the strip

#[test]
fn every_value_is_drawn_whole_in_every_mode() {
    let mut seen = Vec::new();
    for name in SCENES {
        for lang in [PreviewLang::En, PreviewLang::It] {
            for dpi in [96, 120, 144, 192] {
                let h = open(name, lang, dpi);
                let strip = h.screen().strip();
                seen.push((strip.drawn(), strip.labels_shown()));
                for i in 0..4 {
                    let (text, rect, need) = strip.cell_drawn(i);
                    assert!(text.ends_with(&strip.cell_value(i)), "{name} {dpi}: cell {i} draws {text:?}");
                    assert!(rect.w() >= need && need > 0, "{name} {dpi}: cell {i} is cut ({} < {need})", rect.w());
                    assert!(
                        strip.cell_rect(i).l <= rect.l && rect.r <= strip.cell_rect(i).r,
                        "{name}: cell {i} text leaves its cell"
                    );
                }
            }
        }
    }
    for want in [(Mode::Full, true), (Mode::Line, true), (Mode::Line, false)] {
        assert!(seen.contains(&want), "the scenes show {want:?}: {seen:?}");
    }
}

#[test]
fn the_verdict_gives_way_to_the_cells() {
    let h = open("fit_520x400", PreviewLang::En, 96);
    let strip = h.screen().strip();
    assert_eq!(strip.drawn(), Mode::Line);
    assert!(!strip.labels_shown(), "the four values do not fit with their words at 520 px");
    for i in 0..4 {
        assert!(!strip.cell_rect(i).is_empty());
    }
    // The word the cell no longer draws stays in its name and its tooltip, ahead of what the tooltip says.
    let dump = h.a11y_dump();
    assert!(dump.contains("Memory, 58 %"), "the cell is named whole:\n{dump}");
    let tip = strip.cell_description(UiLang::EN, 1);
    assert!(tip.starts_with("Memory 58 % "), "{tip}");
    assert!(!tip.contains('\u{b7}'), "no middle dot, which the tooltip reads as a shortcut: {tip}");
    let wide = open("fit_1100x720", PreviewLang::En, 96);
    let strip = wide.screen().strip();
    assert_eq!(strip.drawn(), Mode::Full);
    assert_eq!(strip.verdict_rect().w(), 236 - 16, "Full keeps its verdict");
    assert_eq!(strip.cell_description(UiLang::EN, 1), strip.cell_tip(UiLang::EN, 1), "the cells draw their words");
}

#[test]
fn full_lays_out_as_the_line_where_a_figure_has_no_room() {
    // A tall window asks for Full; at 520 px the four cells cannot show their label and figure whole beside the verdict.
    let mut scene = load("fit_520x400");
    scene.size = [520, 700];
    for lang in [PreviewLang::En, PreviewLang::It] {
        for dpi in [96, 144] {
            let mut h = open_with(&scene, lang, dpi, Tokens::oled());
            h.render();
            let strip = h.screen().strip();
            assert_eq!(strip.mode(), Mode::Full, "{dpi}: the height asks for Full");
            assert_eq!(strip.drawn(), Mode::Line, "{dpi}: the width draws the line");
            assert_eq!(strip.rect().h(), dpi as i32 * 32 / 96, "{dpi}: at the line's height");
            for i in 0..4 {
                let (text, rect, need) = strip.cell_drawn(i);
                assert!(text.ends_with(&strip.cell_value(i)), "{dpi}: cell {i} draws {text:?}");
                assert!(rect.w() >= need && need > 0, "{dpi}: cell {i} is cut ({} < {need})", rect.w());
            }
        }
    }
}

// ---- the window

#[test]
fn the_main_window_opens_at_the_size_of_the_other_apps() {
    let spec = tasks::app::main_spec("Tasks".to_string(), false);
    assert_eq!((spec.size.w, spec.size.h), (1100, 720));
}
