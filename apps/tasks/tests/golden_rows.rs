//! The rows of Processes: names and icons, the Status column, the heat in the column's hue, the loading and the
//! no-match states. The goldens (the CI runner's base set) and the pure tests over the same scenes.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use oled_ui::art::{compose, Art};
use oled_ui::geom::PointL;
use oled_ui::gfx::image::IconBitmap;
use oled_ui::harness::{golden, Harness};
use oled_ui::model::{CellOut, FgRole, HeatStep, ListModel, TableModel};
use oled_ui::theme::{Corners, HcColors, Preset, SysOverlay, ThemeSpec, Tokens};
use oled_ui::UiLang;
use tasks::app::args::PreviewLang;
use tasks::app::exec::RecordingExecutor;
use tasks::app::launch::RecordingLauncher;
use tasks::app::resolver::{spawn_with, Answer, Backend, Resolver, Started};
use tasks::ui::rows::{RowKind, COL_CPU, COL_IO, COL_MEMORY, COL_NAME, COL_STATUS};
use tasks::ui::scene::{self, Scene};
use tasks::ui::screen::{InjectFrame, TasksScreen};

const SCENES: [&str; 7] =
    ["rows_icons", "rows_hung", "rows_loading", "rows_compact", "rows_no_match", "rows_heat", "rows_hover"];

fn load(name: &str) -> Scene {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes").join(format!("{name}.json"));
    Scene::load(&path).unwrap_or_else(|e| panic!("{e}"))
}

fn rig(scene: &Scene, lang: PreviewLang, dpi: u32, tokens: Tokens) -> Harness<TasksScreen> {
    let launcher = Arc::new(RecordingLauncher::default());
    let exec = Arc::new(RecordingExecutor::default());
    scene::open_with(scene, lang, dpi, tokens, launcher, exec).unwrap_or_else(|e| panic!("{e}"))
}

fn open(name: &str) -> Harness<TasksScreen> {
    let mut h = rig(&load(name), PreviewLang::En, 96, Tokens::oled());
    h.render();
    h
}

fn cell(h: &Harness<TasksScreen>, row: usize, col: oled_ui::model::ColId) -> CellOut {
    let mut out = CellOut::default();
    h.screen().table().model().cell(row, col, &mut out);
    out
}

fn names(h: &Harness<TasksScreen>) -> Vec<String> {
    let m = h.screen().table().model();
    (0..m.len()).map(|i| m.name(i).to_string()).collect()
}

fn row_named(h: &Harness<TasksScreen>, name: &str) -> usize {
    names(h).iter().position(|n| n == name).unwrap_or_else(|| panic!("no row named {name:?}: {:?}", names(h)))
}

// ---- the goldens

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

/// English and Italian at four DPIs, the pseudo-locale at 144, the contrast preset and high contrast at 144.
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
fn golden_rows_every_scene_matches() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden");
    let diff = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("golden").join("tasks");
    for name in SCENES {
        let scene = load(name);
        for c in matrix() {
            let mut h = rig(&scene, c.lang, c.dpi, c.tokens());
            h.assert_named();
            golden::check(&root, &diff, &format!("{name}/{}", c.name()), &h.render());
            if c.lang == PreviewLang::En && c.dpi == 96 && c.theme == Theme::Oled {
                golden::check_text(&root, &diff, &format!("{name}/a11y.txt"), &h.a11y_dump());
            }
        }
    }
}

// ---- names: the program only

#[test]
fn rows_never_show_an_exe_name_or_a_title() {
    for name in SCENES.into_iter().chain(["t1_list_calm", "t3a_grouped", "t3a_tree", "t3a_list", "t3a_hung"]) {
        let mut h = open(name);
        for chord in ["Ctrl+G", "Ctrl+T", "Ctrl+L", "Ctrl+G"] {
            h.key(chord);
            for n in names(&h) {
                assert!(!n.to_lowercase().contains(".exe"), "{name} {chord}: {n:?}");
                assert!(!n.contains('\u{b7}'), "{name} {chord}: {n:?}");
            }
        }
    }
}

#[test]
fn group_heads_count_and_members_say_their_role() {
    let mut h = open("rows_icons");
    let ember = row_named(&h, "Ember (3)");
    let c = cell(&h, ember, COL_NAME);
    assert_eq!(&c.text[c.spans[0].start as usize..c.spans[0].end as usize], " (3)");
    assert_eq!(c.spans[0].fg, FgRole::Tertiary);
    // Open it: the members show the program's name, the one that owns the window adds its role.
    let r = h.screen().table().row_rect(ember).expect("on screen");
    h.click(PointL { x: 184 + 24, y: (r.t + r.b) / 2 });
    h.key("Right");
    let n = names(&h);
    let at = n.iter().position(|x| x == "Ember  main window").expect("the member that owns the window");
    assert_eq!(n.iter().filter(|x| x.as_str() == "Ember").count(), 2, "the other two members: {n:?}");
    let c = cell(&h, at, COL_NAME);
    assert_eq!(&c.text[c.spans[0].start as usize..c.spans[0].end as usize], "  main window");
    assert_eq!(c.spans[0].fg, FgRole::Tertiary);
    assert!(h.screen().table().model().rows[at].depth == 1);
}

// ---- icons

fn tile_of(h: &Harness<TasksScreen>, row: usize) -> IconBitmap {
    let m = h.screen().table().model();
    let ic = cell(h, row, COL_NAME).icon.expect("a row has an icon");
    m.icon(ic, 16).expect("the icon is there").clone()
}

#[test]
fn every_row_kind_has_its_placeholder() {
    let h = open("rows_icons");
    let art = |a: Art| compose(a, 16, None).pixels;
    // Not answered yet: the pending tile. Answered with none: the program tile, or the kind's own.
    assert_eq!(tile_of(&h, row_named(&h, "Orbit")).pixels, art(Art::ProcPending));
    assert_eq!(tile_of(&h, row_named(&h, "Quill")).pixels, art(Art::Program));
    assert_eq!(tile_of(&h, row_named(&h, "Helper")).pixels, art(Art::Program));
    assert_eq!(tile_of(&h, row_named(&h, "dwm")).pixels, art(Art::ProcWindows));
    assert_eq!(tile_of(&h, row_named(&h, "Service host  Windows Audio")).pixels, art(Art::ProcService));
    assert_eq!(tile_of(&h, row_named(&h, "Hardware and drivers")).pixels, art(Art::ProcHardware));
    // A program's own icon is drawn as it is.
    let own = tile_of(&h, row_named(&h, "Prism"));
    assert_eq!((own.width, own.height), (32, 32));
    assert_ne!(own.pixels, art(Art::Program));
    // A section has none.
    assert!(cell(&h, row_named(&h, "Apps"), COL_NAME).icon.is_none());
    assert_ne!(art(Art::ProcPending), art(Art::Program), "the tiles differ");
}

#[test]
fn the_placeholders_follow_the_dpi() {
    let mut h = rig(&load("rows_icons"), PreviewLang::En, 192, Tokens::oled());
    h.render();
    let row = row_named(&h, "Quill");
    let tile = tile_of(&h, row);
    assert_eq!(tile.width, 32, "a 16 px tile at 200 %");
    assert_eq!(tile.pixels, compose(Art::Program, 32, None).pixels);
}

// ---- the Status column

#[test]
fn a_hung_app_says_so_in_the_status_column() {
    let h = open("rows_hung");
    let q = row_named(&h, "Quill");
    let c = cell(&h, q, COL_STATUS);
    assert_eq!((c.text.as_str(), c.fg, c.lead_dot), ("Not responding", FgRole::Attention, Some(FgRole::Attention)));
    assert_eq!(c.role, oled_ui::theme::TypeRole::Caption);
    for other in ["Ember (3)", "Prism", "Orbit"] {
        let c = cell(&h, row_named(&h, other), COL_STATUS);
        assert!(c.text.is_empty() && c.lead_dot.is_none(), "{other}");
    }
    let it = rig(&load("rows_hung"), PreviewLang::It, 96, Tokens::oled());
    let c = cell(&it, row_named(&it, "Quill"), COL_STATUS);
    assert_eq!(c.text, "Non risponde");
}

// ---- heat

#[test]
fn heat_steps_take_the_column_hue() {
    let h = open("rows_heat");
    let steps = |name: &str, col| {
        let c = cell(&h, row_named(&h, name), col);
        (c.heat, c.heat_hue.is_some())
    };
    for (i, want) in [0u8, 1, 2, 3, 4].into_iter().enumerate() {
        let name = format!("App{i}");
        for col in [COL_CPU, COL_MEMORY, COL_IO] {
            assert_eq!(steps(&name, col), (Some(HeatStep(want)), true), "{name} {col:?}");
        }
    }
    // The hues differ by column.
    let hue = |col| cell(&h, row_named(&h, "App4"), col).heat_hue.unwrap();
    assert_ne!(hue(COL_CPU), hue(COL_MEMORY));
    assert_ne!(hue(COL_MEMORY), hue(COL_IO));
    // Mixed: one hot column does not heat the others.
    assert_eq!(steps("Mix0", COL_CPU).0, Some(HeatStep(4)));
    assert_eq!(steps("Mix0", COL_MEMORY).0, Some(HeatStep(0)));
    assert_eq!(steps("Mix1", COL_MEMORY).0, Some(HeatStep(4)));
    assert_eq!(steps("Mix2", COL_IO).0, Some(HeatStep(4)));
    // The quiet steps keep their ink: Ink 3 then Ink 2.
    let ink = |name: &str| cell(&h, row_named(&h, name), COL_CPU).fg;
    assert_eq!((ink("App0"), ink("App1")), (FgRole::Tertiary, FgRole::Secondary));
}

// ---- loading and no match

#[test]
fn until_two_samples_the_rates_are_dashes() {
    let h = open("rows_loading");
    let m = h.screen().table().model();
    let mut seen = 0;
    for (i, e) in m.rows.iter().enumerate() {
        if !matches!(e.kind, RowKind::Proc(_) | RowKind::Group(_)) {
            continue;
        }
        for col in [COL_CPU, COL_IO] {
            let c = cell(&h, i, col);
            assert_eq!((c.text.as_str(), c.fg), ("\u{2014}", FgRole::Tertiary), "row {i}");
        }
        seen += 1;
    }
    assert!(seen > 5);
}

#[test]
fn no_match_names_the_query_and_clears_with_a_button() {
    let mut h = open("rows_no_match");
    assert_eq!(h.screen().table().model().len(), 0);
    let dump = h.a11y_dump();
    assert!(dump.contains("Button \"Clear search\""), "{dump}");
    // The texts, in both languages.
    use tasks::strings::{k, t};
    let line = |lang| oled_sys::i18n::subst(&t(lang, k::TASKS_SEARCH_NONE), &[("q", "xyz")]);
    assert_eq!(line(UiLang::EN), "No process matches \u{ab}xyz\u{bb}");
    assert_eq!(line(UiLang::IT), "Nessun processo corrisponde a \u{ab}xyz\u{bb}");
    assert_eq!(t(UiLang::IT, k::TASKS_SEARCH_NONE_HINT), "Cerca per nome, editore, servizio o PID");
    assert_eq!(t(UiLang::IT, k::TASKS_SEARCH_CLEAR), "Cancella la ricerca");
    // The block sits at a third of the list's height: the button is under the two lines.
    let vp = h.screen().table().viewport();
    let x = (vp.l + vp.r) / 2;
    let top = vp.t + (vp.b - vp.t) / 3;
    h.click(PointL { x, y: top + 18 + 4 + 16 + 12 + 16 });
    assert!(h.screen().table().model().len() > 0, "the button cleared the search");
    assert_eq!(h.screen().parts().search.query(), "");
    // Esc does the same.
    h.key("Ctrl+F").type_text("xyz");
    assert_eq!(h.screen().table().model().len(), 0);
    h.key("Esc");
    assert!(h.screen().table().model().len() > 0);
}

// ---- what the rows ask the resolver

/// What the backend was asked: the kind of request and the exe.
type Log = Arc<Mutex<Vec<(&'static str, String)>>>;

/// A backend that answers nothing and writes down what it was asked.
struct Recorder {
    log: Log,
}

impl Backend for Recorder {
    fn identity(&mut self, _: isize, _: u32, exe: &str) -> (String, Option<String>) {
        self.log.lock().unwrap().push(("identity", exe.to_string()));
        (exe.to_lowercase(), None)
    }
    fn name(&mut self, _: &str, exe: &str, _: Option<&str>) -> Option<String> {
        self.log.lock().unwrap().push(("name", exe.to_string()));
        None
    }
    fn icon(&mut self, exe: &str, _: Option<&str>, _: u16) -> Option<IconBitmap> {
        self.log.lock().unwrap().push(("icon", exe.to_string()));
        None
    }
    fn publisher(&mut self, exe: &str) -> Option<String> {
        self.log.lock().unwrap().push(("publisher", exe.to_string()));
        None
    }
}

fn recording_resolver() -> (Resolver, Log) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let own = Arc::clone(&log);
    let r = spawn_with(move || Recorder { log: own }, |_: Vec<Answer>| {}).expect("the thread starts");
    (r, log)
}

/// Waits until the log stops growing (the thread is idle).
fn settle(log: &Mutex<Vec<(&'static str, String)>>) -> Vec<(&'static str, String)> {
    let mut last = usize::MAX;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        std::thread::sleep(Duration::from_millis(150));
        let now = log.lock().unwrap().len();
        if now == last || Instant::now() > deadline {
            return log.lock().unwrap().clone();
        }
        last = now;
    }
}

fn long_list() -> Scene {
    let mut s = load("rows_heat");
    let proto = s.procs[1].clone();
    s.procs = (0..300u32)
        .map(|i| {
            let mut p = proto.clone();
            p.pid = 1000 + i * 4;
            p.created += u64::from(i);
            p.image = format!("app{i}.exe");
            p.path = Some(format!("C:\\Apps\\app{i}.exe"));
            p
        })
        .collect();
    s.names.clear();
    s.icons.clear();
    s.sort = Some(scene::SceneSort { col: scene::SceneCol::Name, desc: false });
    s
}

#[test]
fn the_resolver_is_asked_for_the_visible_rows_only_and_once() {
    let scene = long_list();
    let mut h = rig(&scene, PreviewLang::En, 96, Tokens::oled());
    h.render();
    let visible = h.screen().table().visible_rows();
    assert!(visible.len() > 5 && visible.len() < 40, "{visible:?}");
    let shown = |h: &Harness<TasksScreen>| -> Vec<String> {
        let t = h.screen().table();
        t.visible_rows()
            .filter_map(|i| match t.model().rows[i].kind {
                RowKind::Proc(k) => scene.procs.iter().find(|p| p.pid == k.pid).and_then(|p| p.path.clone()),
                _ => None,
            })
            .collect()
    };
    let first_rows = shown(&h);
    let (r, log) = recording_resolver();
    h.send(Box::new(Started(r)));
    let asked = settle(&log);
    let paths = |kind: &str| -> Vec<String> {
        let mut v: Vec<String> = asked.iter().filter(|a| a.0 == kind).map(|a| a.1.clone()).collect();
        v.sort();
        v
    };
    let mut want = first_rows.clone();
    want.sort();
    assert_eq!(paths("name"), want, "a name for every visible row, and nothing else");
    assert_eq!(paths("icon"), want, "an icon for every visible row, and nothing else");
    assert!(paths("identity").is_empty() && paths("publisher").is_empty());
    // Frames and repaints ask nothing more.
    for f in scene.frames().into_iter().skip(1) {
        h.send(Box::new(InjectFrame(f)));
    }
    h.render();
    assert_eq!(settle(&log).len(), asked.len(), "each key once");
    // A scroll asks for the rows that came into view, and only them.
    let vp = h.screen().table().viewport();
    h.wheel(PointL { x: (vp.l + vp.r) / 2, y: (vp.t + vp.b) / 2 }, -5.0);
    h.advance(600);
    h.render();
    let after = settle(&log);
    assert!(after.len() > asked.len(), "new rows asked");
    let mut seen = std::collections::HashSet::new();
    for a in &after {
        assert!(seen.insert(a.clone()), "{a:?} was asked twice");
    }
    let now: Vec<String> = shown(&h);
    for a in &after[asked.len()..] {
        assert!(now.contains(&a.1), "{a:?} is not on screen now");
    }
}

// ---- cost

#[test]
fn the_placeholder_tiles_compose_well_inside_the_first_frame() {
    // Five tiles at 200 % (32 px), the biggest size the table asks for: composed once, at the first layout.
    let mut t = tasks::ui::rows::TasksTable::default();
    let start = Instant::now();
    assert!(t.set_art(32, None));
    let took = start.elapsed();
    println!("tiles: {took:?}");
    assert!(took < Duration::from_millis(20), "composing the tiles took {took:?}");
    // Asked again at the same size and look: nothing is composed.
    let start = Instant::now();
    assert!(!t.set_art(32, None));
    assert!(start.elapsed() < Duration::from_millis(1));
    assert!(t.set_art(16, None), "another size composes again");
}
