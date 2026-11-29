//! The window always shows the current state. A window repaints only what was damaged, over the pixels it showed
//! before; after real sequences of inputs and new data (a page switch, the bar folded and unfolded, a search, the first
//! samples arriving after the first frame, a sort, a scroll) the pixels it presents must equal a fresh paint of the same
//! state.

use std::path::Path;
use std::sync::Arc;

use oled_ui::geom::PointL;
use oled_ui::harness::Harness;
use oled_ui::{Lang, RectP, SizeL, Tokens, UiLang};
use tasks::app::args::PreviewLang;
use tasks::app::exec::RecordingExecutor;
use tasks::app::launch::RecordingLauncher;
use tasks::app::Deps;
use tasks::engine::frame::Frame;
use tasks::model::view::Page;
use tasks::ui::head::VIEW_SEG;
use tasks::ui::scene::{self, Scene};
use tasks::ui::screen::{InjectCommand, InjectFrame, TasksScreen};
use tasks::ui::{commands, details};

fn load(name: &str) -> Scene {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes").join(format!("{name}.json"));
    Scene::load(&path).unwrap_or_else(|e| panic!("{e}"))
}

/// The scene in Italian at `dpi`, presented once as a window's first paint.
fn open(name: &str, dpi: u32) -> Harness<TasksScreen> {
    let launcher = Arc::new(RecordingLauncher::default());
    let exec = Arc::new(RecordingExecutor::default());
    let mut h = scene::open(&load(name), PreviewLang::It, dpi, launcher, exec).unwrap_or_else(|e| panic!("{e}"));
    h.present();
    h
}

#[track_caller]
fn clean(h: &mut Harness<TasksScreen>, what: &str) {
    assert_eq!(h.stale(), None, "{what}: the window shows old pixels there");
}

fn centre(r: RectP) -> PointL {
    PointL { x: (r.l + r.r) / 2, y: (r.t + r.b) / 2 }
}

#[test]
fn the_first_samples_after_the_first_frame_reach_the_window() {
    let scene = load("frame_rail");
    for dpi in [96, 120] {
        let launcher = Arc::new(RecordingLauncher::default());
        let exec = Arc::new(RecordingExecutor::default());
        let deps = Deps::inert(UiLang { italian: true, pseudo: false }, launcher, exec);
        let size = SizeL { w: scene.size[0], h: scene.size[1] };
        let mut h = Harness::new(TasksScreen::new(deps), size, dpi, Tokens::oled()).lang(Lang::It);
        h.present();
        for (n, f) in scene.frames().into_iter().enumerate() {
            h.send(Box::new(InjectFrame(f)));
            clean(&mut h, &format!("{dpi} dpi, sample {n}"));
        }
    }
}

#[test]
fn folding_the_bar_and_switching_pages_repaint_the_window() {
    for dpi in [96, 120] {
        let mut h = open("frame_rail", dpi);
        h.key("Ctrl+B");
        assert!(h.screen().chrome().rail_collapsed());
        clean(&mut h, "Ctrl+B folds the bar");
        h.key("Ctrl+B");
        clean(&mut h, "Ctrl+B unfolds it");
        for (chord, page) in [("Ctrl+2", Page::Performance), ("Ctrl+3", Page::Details), ("Ctrl+1", Page::Processes)] {
            h.key(chord);
            assert_eq!(h.screen().chrome().page(), page);
            clean(&mut h, chord);
        }
        h.key("Ctrl+Tab");
        clean(&mut h, "Ctrl+Tab");
        h.key("Ctrl+Shift+Tab");
        clean(&mut h, "Ctrl+Shift+Tab");
        // The bar's entries by the pointer: Performance, Details, Processes (the plates under the toggle).
        for (y, page) in [(102, Page::Performance), (140, Page::Details), (64, Page::Processes)] {
            h.click(PointL { x: 72, y });
            assert_eq!(h.screen().chrome().page(), page, "the click at y {y}");
            clean(&mut h, &format!("a click on {page:?} in the bar"));
        }
        // The fold by the bar's own button, then the pages while it is folded.
        h.click(PointL { x: 8 + 16, y: 6 + 16 });
        assert!(h.screen().chrome().rail_collapsed());
        clean(&mut h, "the bar's button folds it");
        h.key("Ctrl+3");
        clean(&mut h, "Details with the bar folded");
        h.key("Ctrl+B");
        clean(&mut h, "Ctrl+B unfolds it on Details");
    }
}

/// Types `text` one key at a time, the window presented after each.
fn type_slowly(h: &mut Harness<TasksScreen>, text: &str) {
    let mut typed = String::new();
    for c in text.chars() {
        typed.push(c);
        h.type_text(&c.to_string());
        clean(h, &format!("the query reads {typed:?}"));
    }
}

#[test]
fn a_search_and_its_end_repaint_the_window() {
    let mut h = open("frame_rail", 120);
    h.key("Ctrl+F");
    clean(&mut h, "Ctrl+F");
    type_slowly(&mut h, "svc");
    // The list goes empty, then the message says each new query while the list stays empty.
    type_slowly(&mut h, "zzqx");
    h.key("Esc");
    clean(&mut h, "the first Esc clears it");
    h.key("Esc");
    clean(&mut h, "the second Esc returns to the list");
    h.key("Ctrl+3");
    h.key("Ctrl+F");
    h.type_text("svc");
    clean(&mut h, "a query on Details");
}

#[test]
fn a_query_that_finds_nothing_says_each_key_typed() {
    for dpi in [96, 120] {
        let mut h = open("frame_rail", dpi);
        h.key("Ctrl+F");
        type_slowly(&mut h, "zz");
        type_slowly(&mut h, "qx");
        h.key("Backspace");
        clean(&mut h, "a key taken back");
    }
}

#[test]
fn the_view_switch_shows_its_ring_whole_by_the_keyboard() {
    for dpi in [96, 120] {
        let mut h = open("frame_rail", dpi);
        h.key("Ctrl+F");
        h.key("Tab");
        assert_eq!(h.focused().map(|n| n.owner()), Some(VIEW_SEG), "Tab from the field lands on the switch");
        clean(&mut h, "Tab into the switch");
        h.key("Right");
        clean(&mut h, "Right moves the view");
        h.key("Tab");
        assert_ne!(h.focused().map(|n| n.owner()), Some(VIEW_SEG));
        clean(&mut h, "Tab out of the switch");
        h.key("Shift+Tab");
        clean(&mut h, "Shift+Tab back into it");
        h.key("Left");
        clean(&mut h, "Left moves the view back");
        h.key("Shift+Tab");
        clean(&mut h, "Shift+Tab out to the field");
    }
}

#[test]
fn new_samples_sorting_and_scrolling_repaint_the_window() {
    let scene = load("frame_rail");
    let mut h = open("frame_rail", 120);
    for (n, f) in scene.frames().into_iter().enumerate() {
        h.send(Box::new(InjectFrame(f)));
        // A sample repaints what it changed (rows, the strip's cells, the band, the counts), not the bar or the whole.
        let rail = h.screen().chrome().head().rect().l;
        let damage = h.pending_damage();
        assert!(damage.iter().all(|r| r.l >= rail), "sample {n} repaints the bar: {damage:?}");
        clean(&mut h, &format!("sample {n} again"));
    }
    let vp = h.screen().table().viewport();
    let at = PointL { x: (vp.l + vp.r) / 2 * 96 / 120, y: (vp.t + 40) * 96 / 120 };
    h.hover(at);
    clean(&mut h, "the pointer over the list holds the order");
    h.wheel(at, -3.0);
    clean(&mut h, "a scroll of the list");
    h.wheel(at, 3.0);
    clean(&mut h, "and back");
    let r = h.screen().table().row_rect(3).expect("a row on screen");
    h.click(PointL { x: centre(r).x * 96 / 120, y: centre(r).y * 96 / 120 });
    clean(&mut h, "a row selected");
    h.key("Down").key("Down");
    clean(&mut h, "the selection moved by keys");
    h.hover(PointL { x: 5, y: 5 });
    clean(&mut h, "the pointer left the list");
    for (chord, page) in [("Ctrl+2", "Performance"), ("Ctrl+3", "Details")] {
        h.key(chord);
        for (n, f) in scene.frames().into_iter().enumerate() {
            h.send(Box::new(InjectFrame(f)));
            clean(&mut h, &format!("sample {n} on {page}"));
        }
    }
}

/// Samples with real-looking system figures, on the pages that show them (the strip's cells and verdict, the
/// Performance page): each repaints what it changed, never the bar, so never the whole window.
#[test]
fn a_sample_repaints_neither_the_bar_nor_the_whole_window() {
    let scene = load("fit_1100x720");
    for dpi in [96, 120] {
        let mut h = open("fit_1100x720", dpi);
        for (chord, page) in [("Ctrl+1", Page::Processes), ("Ctrl+2", Page::Performance)] {
            h.key(chord);
            assert_eq!(h.screen().chrome().page(), page);
            clean(&mut h, &format!("{dpi} dpi, {page:?}"));
            for (n, f) in scene.frames().into_iter().enumerate() {
                h.send(Box::new(InjectFrame(f)));
                let rail = h.screen().chrome().head().rect().l;
                let damage = h.pending_damage();
                let what = format!("{dpi} dpi, {page:?}, sample {n}");
                assert!(damage.iter().all(|r| r.l >= rail), "{what} repaints the bar: {damage:?}");
                clean(&mut h, &what);
            }
        }
    }
}

/// Where the full strip loses its room to wider figures, the line takes its place and everything under it moves (and
/// back): the window repaints all of that. Widths where the four cells fit with some figures and not with others.
#[test]
fn the_strip_turning_into_the_line_repaints_what_moved() {
    let scene = load("fit_1100x720");
    let mut turned = 0;
    for dpi in [96, 120] {
        for w in [580, 590, 600] {
            let launcher = Arc::new(RecordingLauncher::default());
            let exec = Arc::new(RecordingExecutor::default());
            let deps = Deps::inert(UiLang { italian: true, pseudo: false }, launcher, exec);
            let size = SizeL { w, h: 720 };
            let mut h = Harness::new(TasksScreen::new(deps), size, dpi, Tokens::oled()).lang(Lang::It);
            h.present();
            let mut drawn = h.screen().strip().drawn();
            for (n, f) in scene.frames().into_iter().enumerate() {
                h.send(Box::new(InjectFrame(f)));
                clean(&mut h, &format!("{dpi} dpi, {w} px wide, sample {n}"));
                let now = h.screen().strip().drawn();
                turned += usize::from(now != drawn);
                drawn = now;
            }
        }
    }
    assert!(turned > 0, "no width turned the full strip into the line");
}

/// The Run sheet's OK turns live at the first character typed and grey again when the field is empty; an entry taken
/// from the history turns it live too. Each change repaints the button.
#[test]
fn the_run_sheet_repaints_its_ok_button_when_it_turns_live() {
    for dpi in [96, 120] {
        let mut h = open("frame_rail", dpi);
        h.key("Ctrl+N");
        clean(&mut h, &format!("{dpi} dpi: Ctrl+N"));
        h.type_text("c");
        clean(&mut h, &format!("{dpi} dpi: the first character turns OK live"));
        h.type_text("h");
        clean(&mut h, &format!("{dpi} dpi: a second character"));
        h.key("Backspace").key("Backspace");
        clean(&mut h, &format!("{dpi} dpi: the field emptied turns OK grey"));
        h.type_text("calc").key("Enter");
        clean(&mut h, &format!("{dpi} dpi: the command run closes the sheet"));
        h.key("Ctrl+N");
        h.key("Ctrl+A").key("Backspace");
        clean(&mut h, &format!("{dpi} dpi: the sheet again, its field emptied"));
        h.key("Alt+Down");
        assert!(!h.menus().is_empty(), "{dpi} dpi: Alt+Down opens the history");
        clean(&mut h, &format!("{dpi} dpi: the history open"));
        h.key("Enter");
        clean(&mut h, &format!("{dpi} dpi: an entry of the history taken turns OK live"));
    }
    let scene = load("fit_1100x720");
    let mut h = open("fit_1100x720", 120);
    let first = scene.frames().into_iter().next().expect("a frame");
    h.send(Box::new(InjectFrame(first)));
    h.key("Ctrl+N").type_text("c");
    clean(&mut h, "a sample, Ctrl+N and a character");
    h.type_text("h");
    clean(&mut h, "a second character");
}

/// The band's Altro button shows its open plate while its menu is open and its rest look once the menu closes, opened
/// by the pointer or by the keys.
#[test]
fn the_band_menus_repaint_their_button_when_they_open_and_close() {
    for dpi in [96, 120] {
        let mut h = open("frame_rail", dpi);
        h.key("Ctrl+3");
        clean(&mut h, &format!("{dpi} dpi: Details"));
        let s = dpi as i32;
        let row = h.screen().table().row_rect(2).expect("a row on screen");
        h.click(PointL { x: centre(row).x * 96 / s, y: centre(row).y * 96 / s });
        clean(&mut h, &format!("{dpi} dpi: a row selected"));
        let menus = h.menus().len();
        let more = h.screen().parts().band.bar().and_then(|b| b.more_rect()).expect("Altro on screen");
        h.click(PointL { x: centre(more).x * 96 / s, y: centre(more).y * 96 / s });
        assert!(h.menus().len() > menus, "{dpi} dpi: the click opens Altro");
        clean(&mut h, &format!("{dpi} dpi: Altro open by the pointer"));
        h.hover(PointL { x: 5, y: 300 });
        clean(&mut h, &format!("{dpi} dpi: the pointer away, Altro still open"));
        h.key("Esc");
        clean(&mut h, &format!("{dpi} dpi: Esc closes it"));
        let more = h.screen().parts().band.bar().and_then(|b| b.more_node()).expect("the band has Altro");
        for _ in 0..40 {
            if h.focused() == Some(more) {
                break;
            }
            h.key("Tab");
        }
        assert_eq!(h.focused(), Some(more), "{dpi} dpi: Tab reaches Altro");
        clean(&mut h, &format!("{dpi} dpi: Tab on Altro"));
        for key in ["Enter", "Space", "Down"] {
            let menus = h.menus().len();
            h.key(key);
            assert!(h.menus().len() > menus, "{dpi} dpi: {key} opens Altro");
            clean(&mut h, &format!("{dpi} dpi: Altro open by {key}"));
            h.key("Esc");
            clean(&mut h, &format!("{dpi} dpi: Esc after {key}"));
        }
    }
}

// The general property, by random sequences: after any sequence of keys, typing, clicks, hovers, wheel turns, time,
// samples and activation flips, the window presented after each step equals a fresh paint of the same state. The
// sequences come from fixed seeds, so a failure is the same on every run and machine; it prints the seed and the
// shortest failing sequence found.

/// SplitMix64: a small generator whose output depends on the seed only.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: i32) -> i32 {
        (self.next() % n.max(1) as u64) as i32
    }

    fn pick<T: Copy>(&mut self, v: &[T]) -> T {
        v[self.below(v.len() as i32) as usize]
    }
}

/// One step of a sequence; points in logical px.
#[derive(Clone, Copy, Debug)]
enum Step {
    Key(&'static str),
    Char(char),
    Click(i32, i32),
    RightClick(i32, i32),
    Hover(i32, i32),
    Wheel(i32, i32, i8),
    Wait(u32),
    Sample,
    Active(bool),
    /// On Details: a column of the chooser shown or hidden, or the chooser opened (by the number), as its pick
    /// reaches the window.
    Column(u8),
}

/// Every key of the window's own (pages, fold, search, run, menus) and of its lists and sheets.
const KEYS: &str = "Tab Tab Shift+Tab Up Down Down Left Right Home End PgUp PgDn Esc Esc Enter Space Backspace Delete \
    Ctrl+1 Ctrl+2 Ctrl+3 Ctrl+Tab Ctrl+Shift+Tab Ctrl+B Ctrl+F Ctrl+N Ctrl+A Alt+Down Shift+F10 Apps F5";

/// Characters typed: matches and no match, a space, digits.
const CHARS: &[char] = &['s', 'v', 'c', 'h', 'o', 'e', 'x', 'z', 'q', ' ', '1', '.'];

/// A point of the window, more often where the controls are (the head and band, the bar, the status line).
fn point(r: &mut Rng, size: SizeL) -> (i32, i32) {
    let (w, h) = (size.w, size.h);
    match r.below(6) {
        0 => (r.below(w), r.below(130.min(h))),
        1 => (r.below(220.min(w)), r.below(h)),
        2 => (r.below(w), h - 1 - r.below(60.min(h))),
        3 => (w / 4 + r.below(w / 2), h / 4 + r.below(h / 2)),
        _ => (r.below(w), r.below(h)),
    }
}

/// `n` steps from `seed` for a window of `size`. A wheel turn is often followed by frames of its animation, so the
/// list moves while other things happen.
fn sequence(seed: u64, n: usize, size: SizeL) -> Vec<Step> {
    let mut r = Rng(seed);
    let keys: Vec<&'static str> = KEYS.split_whitespace().collect();
    let mut active = true;
    let mut out = Vec::with_capacity(n + 8);
    while out.len() < n {
        let step = match r.below(100) {
            0..=28 => Step::Key(r.pick(&keys)),
            29..=35 => Step::Char(r.pick(CHARS)),
            36..=46 => {
                let (x, y) = point(&mut r, size);
                Step::Click(x, y)
            }
            47..=48 => {
                let (x, y) = point(&mut r, size);
                Step::RightClick(x, y)
            }
            49..=62 => {
                let (x, y) = point(&mut r, size);
                Step::Hover(x, y)
            }
            63..=72 => {
                let (x, y) = point(&mut r, size);
                out.push(Step::Wheel(x, y, r.pick(&[-3, -1, 1, 3])));
                for _ in 0..r.below(6) {
                    out.push(Step::Wait(16));
                }
                continue;
            }
            73..=85 => Step::Wait(r.pick(&[16, 16, 16, 33, 50, 130, 300, 1100])),
            86..=95 => Step::Sample,
            96..=97 => Step::Column(r.below(250) as u8),
            _ => {
                active = !active;
                Step::Active(active)
            }
        };
        out.push(step);
    }
    out.truncate(n);
    out
}

/// A window of the scene at `size` and `dpi`, presented once, and the scene's samples to come.
fn window_of(scene: &Scene, size: SizeL, dpi: u32) -> (Harness<TasksScreen>, std::vec::IntoIter<Frame>) {
    let mut scene = scene.clone();
    scene.size = [size.w, size.h];
    scene.ticks = scene.ticks.max(40);
    let frames = scene.frames().into_iter();
    let launcher = Arc::new(RecordingLauncher::default());
    let exec = Arc::new(RecordingExecutor::default());
    let mut h = scene::open(&scene, PreviewLang::It, dpi, launcher, exec).unwrap_or_else(|e| panic!("{e}"));
    h.present();
    (h, frames)
}

fn apply(h: &mut Harness<TasksScreen>, frames: &mut std::vec::IntoIter<Frame>, s: Step) {
    let at = |x, y| PointL { x, y };
    match s {
        Step::Key(k) => {
            h.key(k);
        }
        Step::Char(c) => {
            h.type_text(&c.to_string());
        }
        Step::Click(x, y) => {
            h.click(at(x, y));
        }
        Step::RightClick(x, y) => {
            h.right_click(at(x, y));
        }
        Step::Hover(x, y) => {
            h.hover(at(x, y));
        }
        Step::Wheel(x, y, n) => {
            h.wheel(at(x, y), f32::from(n));
        }
        Step::Wait(ms) => {
            h.advance(ms);
        }
        Step::Sample => {
            if let Some(f) = frames.next() {
                h.send(Box::new(InjectFrame(f)));
            }
        }
        Step::Active(on) => {
            h.set_active(on);
        }
        Step::Column(n) => {
            if h.screen().chrome().page() == Page::Details {
                let ids: Vec<_> =
                    (1..64).map(details::toggle_command).filter(|c| details::toggle_index(*c).is_some()).collect();
                let id = if n % 5 == 0 { commands::COLUMNS } else { ids[usize::from(n) % ids.len()] };
                h.send(Box::new(InjectCommand(id)));
            }
        }
    }
}

/// Runs `steps`, presenting after each: the index of the first step that leaves stale pixels, and where.
fn first_stale(scene: &Scene, size: SizeL, dpi: u32, steps: &[Step]) -> Option<(usize, RectP)> {
    let (mut h, mut frames) = window_of(scene, size, dpi);
    for (i, s) in steps.iter().enumerate() {
        apply(&mut h, &mut frames, *s);
        h.present();
        if let Some(r) = h.stale() {
            return Some((i, r));
        }
    }
    None
}

/// The failing prefix made shorter: steps left out one chunk at a time while the window still goes stale.
fn shrink(scene: &Scene, size: SizeL, dpi: u32, mut steps: Vec<Step>) -> (Vec<Step>, RectP) {
    let mut bad = first_stale(scene, size, dpi, &steps).expect("the sequence fails");
    steps.truncate(bad.0 + 1);
    let mut chunk = steps.len() / 2;
    let mut runs = 0;
    while chunk > 0 && runs < 400 {
        let mut i = 0;
        while i + chunk <= steps.len() && runs < 400 {
            let mut fewer = steps.clone();
            fewer.drain(i..i + chunk);
            runs += 1;
            match first_stale(scene, size, dpi, &fewer) {
                Some(b) => {
                    fewer.truncate(b.0 + 1);
                    steps = fewer;
                    bad = b;
                }
                None => i += chunk,
            }
        }
        chunk /= 2;
    }
    (steps, bad.1)
}

/// Every seed at every DPI on `scene` at `size`.
fn random_sequences(name: &str, size: SizeL, seeds: &[u64], n: usize) {
    let scene = load(name);
    for dpi in [96, 120, 144] {
        for &seed in seeds {
            let steps = sequence(seed, n, size);
            if first_stale(&scene, size, dpi, &steps).is_some() {
                let (short, at) = shrink(&scene, size, dpi, steps);
                panic!(
                    "{name} at {}x{} and {dpi} dpi, seed {seed:#x}: the window shows old pixels at {at:?} after {} steps: {short:?}",
                    size.w,
                    size.h,
                    short.len()
                );
            }
        }
    }
}

const SEEDS: [u64; 6] = [0x5EED_0001, 0x5EED_0002, 0x5EED_0003, 0x5EED_0004, 0x5EED_0005, 0x5EED_0006];

#[test]
fn random_sequences_keep_the_window_true_at_1100x720() {
    random_sequences("fit_1100x720", SizeL { w: 1100, h: 720 }, &SEEDS, 150);
}

#[test]
fn random_sequences_keep_the_window_true_at_800x560() {
    random_sequences("fit_1100x720", SizeL { w: 800, h: 560 }, &SEEDS, 150);
}

#[test]
fn random_sequences_keep_the_window_true_when_narrow() {
    random_sequences("fit_1100x720", SizeL { w: 590, h: 640 }, &SEEDS, 150);
    random_sequences("frame_rail", SizeL { w: 520, h: 400 }, &SEEDS, 150);
}

#[test]
fn random_sequences_keep_the_window_true_on_the_rail_scene() {
    let scene = load("frame_rail");
    random_sequences("frame_rail", SizeL { w: scene.size[0], h: scene.size[1] }, &SEEDS, 150);
}

/// Sequences found by hand or by the random sequences, kept as they are: a hidden table's scroll animation on another
/// page, the band's Altro after Esc, a ring next to a list that scrolls, the Run sheet over a list that scrolls, the
/// Performance head's label moved by a later layout after the samples changed the width of its figure, a row's hover
/// action left by the pointer inside its row.
#[test]
fn the_sequences_found_keep_the_window_true() {
    let rail = load("frame_rail");
    let fit = load("fit_1100x720");
    let (rail_size, fit_size) = (SizeL { w: 1280, h: 800 }, SizeL { w: 1100, h: 720 });
    let cases: [(&Scene, SizeL, u32, Vec<Step>); 8] = [
        (
            &rail,
            rail_size,
            120,
            vec![Step::Sample, Step::Sample, Step::Wheel(443, 640, -3), Step::Key("Ctrl+2"), Step::Wait(16)],
        ),
        (
            &rail,
            rail_size,
            120,
            vec![Step::Wheel(443, 640, -3), Step::Key("Ctrl+3"), Step::Wait(130), Step::Key("Ctrl+1")],
        ),
        (
            &fit,
            fit_size,
            120,
            vec![
                Step::Key("Ctrl+B"),
                Step::Wheel(550, 400, -3),
                Step::RightClick(550, 300),
                Step::Key("Tab"),
                Step::Wait(16),
            ],
        ),
        (
            &fit,
            SizeL { w: 800, h: 560 },
            96,
            vec![Step::Key("Ctrl+B"), Step::Wheel(68, 161, -3), Step::Click(625, 11), Step::Wait(16)],
        ),
        (
            &fit,
            fit_size,
            96,
            vec![
                Step::Sample,
                Step::Sample,
                Step::Sample,
                Step::Click(1010, 78),
                Step::Click(512, 218),
                Step::Key("Ctrl+B"),
                Step::Key("Home"),
            ],
        ),
        (&rail, rail_size, 96, vec![Step::Click(630, 88), Step::Click(416, 9), Step::Key("End")]),
        (
            &fit,
            fit_size,
            96,
            vec![
                Step::Sample,
                Step::Sample,
                Step::Key("Ctrl+2"),
                Step::Sample,
                Step::Sample,
                Step::Click(334, 184),
                Step::Click(482, 318),
                Step::Sample,
                Step::Sample,
                Step::Wheel(957, 170, 1),
            ],
        ),
        (
            &fit,
            SizeL { w: 590, h: 640 },
            96,
            vec![Step::Key("F5"), Step::RightClick(231, 291), Step::Sample, Step::Wheel(71, 311, -1)],
        ),
    ];
    for (scene, size, dpi, steps) in cases {
        if let Some((i, at)) = first_stale(scene, size, dpi, &steps) {
            panic!("{}x{} at {dpi} dpi: old pixels at {at:?} after step {i} of {steps:?}", size.w, size.h);
        }
    }
}

/// The list's scroll animation goes on after a page switch: the hidden table moves no pixel of the page shown.
#[test]
fn a_hidden_list_that_still_scrolls_moves_nothing_on_screen() {
    let scene = load("frame_rail");
    for dpi in [96, 120] {
        for chord in ["Ctrl+2", "Ctrl+3"] {
            let mut h = open("frame_rail", dpi);
            for f in scene.frames().into_iter().take(2) {
                h.send(Box::new(InjectFrame(f)));
            }
            clean(&mut h, "two samples");
            let vp = h.screen().table().viewport();
            let s = dpi as i32;
            let at = PointL { x: centre(vp).x * 96 / s, y: centre(vp).y * 96 / s };
            h.wheel(at, -3.0);
            clean(&mut h, "the wheel over the list");
            h.key(chord);
            clean(&mut h, chord);
            for n in 0..20 {
                h.advance(16);
                clean(&mut h, &format!("{dpi} dpi, {chord}, frame {n} of the animation"));
            }
        }
    }
}

/// Pausa's ring reaches over the list's last pixels: a scroll of the list leaves no piece of it inside.
#[test]
fn a_ring_next_to_a_list_that_scrolls_stays_whole() {
    for dpi in [96, 120, 144] {
        let mut h = open("fit_1100x720", dpi);
        let vp = h.screen().table().viewport();
        let s = dpi as i32;
        let at = PointL { x: centre(vp).x * 96 / s, y: centre(vp).y * 96 / s };
        // Tab to the status line's Pausa, the last stop.
        h.key("Shift+Tab");
        clean(&mut h, &format!("{dpi} dpi: Shift+Tab"));
        for notches in [-3.0, -3.0, 3.0, -1.0] {
            h.wheel(at, notches);
            for n in 0..14 {
                h.advance(16);
                clean(&mut h, &format!("{dpi} dpi: {notches} notches, frame {n}"));
            }
        }
    }
}

/// While a query stands, a sample repaints what it changed (the rows, the strip, the counts), never the whole window.
#[test]
fn a_sample_while_a_query_stands_never_repaints_the_whole_window() {
    let scene = load("fit_1100x720");
    for dpi in [96, 120] {
        let mut h = open("fit_1100x720", dpi);
        h.key("Ctrl+F");
        h.type_text("s");
        clean(&mut h, &format!("{dpi} dpi: a query"));
        let s = dpi as i32;
        let client = RectP::wh(0, 0, 1100 * s / 96, 720 * s / 96);
        for (n, f) in scene.frames().into_iter().enumerate() {
            h.send(Box::new(InjectFrame(f)));
            let damage = h.pending_damage();
            let what = format!("{dpi} dpi, sample {n} with the query");
            assert!(!damage.contains(&client), "{what} repaints the whole window");
            clean(&mut h, &what);
        }
    }
}

/// One step, then the window presented and compared with a fresh paint.
#[track_caller]
fn step(h: &mut Harness<TasksScreen>, frames: &mut std::vec::IntoIter<Frame>, s: Step, what: &str) {
    apply(h, frames, s);
    h.present();
    assert_eq!(h.stale(), None, "{what} ({s:?}): the window shows old pixels there");
}

/// Details as the fixes left it: each column of the chooser added in turn (the columns fit the width), samples
/// arriving, Ctrl+N's sheet and Esc, a search, then the columns taken away again; and a search in Groups while
/// samples arrive.
#[test]
fn details_with_added_columns_and_a_search_in_groups_keep_the_window_true() {
    let scene = load("fit_1100x720");
    let ids: Vec<_> = (1..64).map(details::toggle_command).filter(|c| details::toggle_index(*c).is_some()).collect();
    let sizes = [(SizeL { w: 1100, h: 720 }, 96), (SizeL { w: 800, h: 560 }, 120), (SizeL { w: 590, h: 640 }, 144)];
    for (size, dpi) in sizes {
        let what = |w: &str| format!("{}x{} at {dpi} dpi: {w}", size.w, size.h);
        let (mut h, mut frames) = window_of(&scene, size, dpi);
        step(&mut h, &mut frames, Step::Key("Ctrl+3"), &what("Details"));
        step(&mut h, &mut frames, Step::Sample, &what("a sample on Details"));
        for (n, id) in ids.iter().enumerate() {
            h.send(Box::new(InjectCommand(*id)));
            h.present();
            assert_eq!(h.stale(), None, "{}", what(&format!("column {n} of the chooser")));
            step(&mut h, &mut frames, Step::Sample, &what(&format!("a sample after column {n}")));
        }
        for s in [Step::Key("Ctrl+N"), Step::Char('x'), Step::Key("Esc"), Step::Key("Ctrl+F"), Step::Char('s')] {
            step(&mut h, &mut frames, s, &what("the sheet and a search on Details"));
        }
        step(&mut h, &mut frames, Step::Sample, &what("a sample under the query"));
        step(&mut h, &mut frames, Step::Key("Esc"), &what("the query cleared"));
        for id in &ids {
            h.send(Box::new(InjectCommand(*id)));
            h.present();
            assert_eq!(h.stale(), None, "{}", what("a column taken away"));
        }
        step(&mut h, &mut frames, Step::Sample, &what("a sample with the first columns"));
        // Groups (the scene's view) with a query that finds groups of one process, while samples arrive.
        step(&mut h, &mut frames, Step::Key("Ctrl+1"), &what("Processes"));
        step(&mut h, &mut frames, Step::Key("Ctrl+F"), &what("the search"));
        for c in ['s', 'v', 'c'] {
            step(&mut h, &mut frames, Step::Char(c), &what("a query in Groups"));
            step(&mut h, &mut frames, Step::Sample, &what("a sample under the query in Groups"));
        }
        step(&mut h, &mut frames, Step::Key("Esc"), &what("the query cleared in Groups"));
        step(&mut h, &mut frames, Step::Sample, &what("a sample after the query"));
    }
}

/// The pointer over the list holds the order and leaving it frees the order: the status line says so, and the window
/// is never repainted whole for it.
#[test]
fn holding_the_order_repaints_the_status_line_only() {
    for dpi in [96, 120] {
        let mut h = open("fit_1100x720", dpi);
        let s = dpi as i32;
        let client = RectP::wh(0, 0, 1100 * s / 96, 720 * s / 96);
        let vp = h.screen().table().viewport();
        let inside = PointL { x: centre(vp).x * 96 / s, y: centre(vp).y * 96 / s };
        let outside = PointL { x: 700, y: 40 };
        let (mut held, mut freed) = (false, false);
        for at in [inside, outside, inside, outside] {
            h.hover(at);
            for n in 0..300 {
                let damage = h.pending_damage();
                assert!(!damage.contains(&client), "{dpi} dpi, {at:?} after {n} frames: the whole window repainted");
                if n % 8 == 0 {
                    clean(&mut h, &format!("{dpi} dpi, {at:?} after {n} frames"));
                } else {
                    h.present();
                }
                held |= h.screen().chrome().held();
                freed |= held && !h.screen().chrome().held();
                h.advance(16);
            }
            clean(&mut h, &format!("{dpi} dpi, {at:?} at rest"));
        }
        assert!(held && freed, "{dpi} dpi: the order was held and freed ({held}, {freed})");
    }
}
