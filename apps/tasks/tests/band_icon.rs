//! The band's selection shows the picture its row shows, and the first frame speaks the window's language.

use std::path::Path;
use std::sync::Arc;

use oled_ui::geom::PointL;
use oled_ui::gfx::image::IconBitmap;
use oled_ui::harness::Harness;
use oled_ui::model::{CellOut, ListModel, TableModel};
use oled_ui::theme::Tokens;
use tasks::app::args::PreviewLang;
use tasks::app::exec::RecordingExecutor;
use tasks::app::launch::RecordingLauncher;
use tasks::ui::rows::COL_NAME;
use tasks::ui::scene::{self, Scene};
use tasks::ui::screen::TasksScreen;

fn load(name: &str) -> Scene {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes").join(format!("{name}.json"));
    Scene::load(&path).unwrap_or_else(|e| panic!("{e}"))
}

fn open(name: &str, lang: PreviewLang) -> Harness<TasksScreen> {
    let launcher = Arc::new(RecordingLauncher::default());
    let exec = Arc::new(RecordingExecutor::default());
    let mut h =
        scene::open_with(&load(name), lang, 96, Tokens::oled(), launcher, exec).unwrap_or_else(|e| panic!("{e}"));
    h.render();
    h
}

fn names(h: &Harness<TasksScreen>) -> Vec<String> {
    let m = h.screen().table().model();
    (0..m.len()).map(|i| m.name(i).to_string()).collect()
}

fn row_named(h: &Harness<TasksScreen>, name: &str) -> usize {
    names(h).iter().position(|n| n == name).unwrap_or_else(|| panic!("no row named {name:?}: {:?}", names(h)))
}

fn click_row(h: &mut Harness<TasksScreen>, row: usize) {
    let r = h.screen().table().row_rect(row).expect("on screen");
    h.click(PointL { x: (r.l + r.r) / 2, y: (r.t + r.b) / 2 });
    h.render();
}

/// What the row of `row` shows as its icon.
fn tile_of(h: &Harness<TasksScreen>, row: usize) -> IconBitmap {
    let mut out = CellOut::default();
    let m = h.screen().table().model();
    m.cell(row, COL_NAME, &mut out);
    m.icon(out.icon.expect("a row has an icon"), 16).expect("the icon is there").clone()
}

fn band_icon(h: &Harness<TasksScreen>) -> Option<IconBitmap> {
    h.screen().parts().band.bar().expect("the band exists").selection_icon().cloned()
}

#[test]
fn the_band_shows_the_picture_of_the_selected_row() {
    let mut h = open("rows_icons", PreviewLang::En);
    // A program's own icon, the pending tile, and the placeholders of the kinds.
    for name in ["Ember (3)", "Prism", "Orbit", "Quill", "dwm", "Service host  Windows Audio"] {
        let row = row_named(&h, name);
        click_row(&mut h, row);
        let row = row_named(&h, name);
        let want = tile_of(&h, row);
        let got = band_icon(&h).unwrap_or_else(|| panic!("{name}: the band has no picture"));
        assert_eq!((got.width, got.height, &got.pixels), (want.width, want.height, &want.pixels), "{name}");
    }
}

#[test]
fn the_own_icon_is_not_a_placeholder() {
    let mut h = open("rows_icons", PreviewLang::En);
    let prism = row_named(&h, "Prism");
    click_row(&mut h, prism);
    let own = band_icon(&h).expect("a picture");
    assert_eq!((own.width, own.height), (32, 32), "the program's own bitmap");
    let quill = row_named(&h, "Quill");
    click_row(&mut h, quill);
    assert_ne!(band_icon(&h).expect("a picture").pixels, own.pixels);
}

#[test]
fn the_roles_scene_band_shows_the_row_picture() {
    let mut h = open("rows_roles", PreviewLang::En);
    let ember = names(&h).iter().position(|n| n.starts_with("Ember")).expect("an Ember row");
    click_row(&mut h, ember);
    let want = tile_of(&h, ember);
    assert_eq!(band_icon(&h).expect("a picture").pixels, want.pixels);
}

#[test]
fn several_rows_keep_the_window_glyph_and_none_has_no_picture() {
    let mut h = open("rows_icons", PreviewLang::En);
    assert!(band_icon(&h).is_none(), "nothing selected");
    let a = row_named(&h, "Prism");
    click_row(&mut h, a);
    assert!(band_icon(&h).is_some());
    h.key("Ctrl+A");
    h.render();
    assert!(band_icon(&h).is_none(), "a selection of many keeps the glyph");
}

#[test]
fn the_first_frame_speaks_the_window_language() {
    let h = open("t1_first_frame", PreviewLang::It);
    let n = names(&h);
    assert!(n.iter().any(|x| x == "Processo inattivo di sistema"), "{n:?}");
    assert!(n.iter().any(|x| x.starts_with("Host di servizio")), "{n:?}");
    assert!(!n.iter().any(|x| x.contains("System Idle Process") || x.starts_with("Service host")), "{n:?}");
    let en = open("t1_first_frame", PreviewLang::En);
    let n = names(&en);
    assert!(n.iter().any(|x| x == "System Idle Process"), "{n:?}");
}
