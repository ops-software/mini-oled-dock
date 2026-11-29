//! The line glyphs of the menus: Copy path, Properties and Open in File Explorer carry theirs wherever they appear, the
//! New menu's folder uses the folder-with-plus glyph, and a drive's bar on Home is in the disk hue. Plain tests over the
//! fakes: no window, no shell host, no file system.

use std::rc::Rc;

use files_engine::fakes::{self, Fakes};
use files_engine::home;
use files_engine::keys::{self, Cmd};
use files_engine::listing::WidePath;
use files_engine::menu;
use files_engine::toolmenus;
use files_engine::window::FilesScreen;
use oled_trust::frame::files::Location;
use oled_ui::harness::Harness;
use oled_ui::{CommandId, Glyph, MenuItem, Screen, SizeL, Tokens, UiLang};

const DIR: &str = r"C:\made-up\glyph-folder";

fn screen() -> Harness<FilesScreen> {
    menu::set_shift_for_tests(Some(false));
    let f = Fakes::new();
    let dir = WidePath::parse(DIR).unwrap();
    f.enumr.queue(&dir, fakes::listing(&[("notes.txt", false, 1_200, fakes::FT_2026_11_21)]));
    let shared = f.shared(UiLang::EN);
    let tab = shared.new_tab();
    let fs = FilesScreen::new(Rc::clone(&shared), 1, Location::Fs(dir), None, tab);
    let mut h = Harness::new(fs, SizeL { w: 900, h: 600 }, 96, Tokens::oled());
    h.render();
    f.pump(&mut h, 1);
    h.render();
    h
}

/// The glyph of a menu entry: a command's from the screen's table, a custom entry's own.
fn glyph_of(s: &FilesScreen, items: &[MenuItem], cmd: Cmd) -> Option<Glyph> {
    let id = CommandId(cmd as u32);
    items.iter().find_map(|i| match i {
        MenuItem::Command(c) if *c == id => s.commands().get(id).and_then(|c| c.glyph),
        MenuItem::Custom { id: c, glyph, .. } if *c == id => *glyph,
        _ => None,
    })
}

#[test]
fn more_menu_carries_the_path_properties_and_explorer_glyphs() {
    let h = screen();
    let items = toolmenus::more_items(h.screen());
    assert_eq!(glyph_of(h.screen(), &items, Cmd::CopyPath), Some(Glyph::CmdCopy));
    assert_eq!(glyph_of(h.screen(), &items, Cmd::Properties), Some(Glyph::LineInfo));
    assert_eq!(glyph_of(h.screen(), &items, Cmd::OpenInExplorer), Some(Glyph::LineExternal));
}

#[test]
fn context_menu_carries_the_path_and_properties_glyphs() {
    let mut h = screen();
    let r = h.screen().tabs().active().table.row_rect(0).expect("the row is in view");
    h.right_click(oled_ui::PointL { x: r.l + 120, y: (r.t + r.b) / 2 });
    let items = h.menus()[0].items.clone();
    assert_eq!(glyph_of(h.screen(), &items, Cmd::CopyPath), Some(Glyph::CmdCopy));
    assert_eq!(glyph_of(h.screen(), &items, Cmd::Properties), Some(Glyph::LineInfo));
}

#[test]
fn only_those_three_commands_get_a_menu_glyph() {
    let with: Vec<Cmd> = [Cmd::CopyPath, Cmd::Properties, Cmd::OpenInExplorer, Cmd::Open, Cmd::Rename, Cmd::SelectAll]
        .into_iter()
        .filter(|c| keys::menu_glyph(*c).is_some())
        .collect();
    assert_eq!(with, [Cmd::CopyPath, Cmd::Properties, Cmd::OpenInExplorer]);
}

#[test]
fn new_menu_folder_uses_the_new_folder_glyph() {
    let h = screen();
    let items = toolmenus::new_items(h.screen());
    assert_eq!(glyph_of(h.screen(), &items, Cmd::NewFolder), Some(Glyph::CmdNewFolder));
}

#[test]
fn home_bar_ink_is_the_disk_hue_then_attention() {
    let t = Tokens::oled();
    let c = &t.color;
    assert_eq!(home::bar_ink(c, false, 0), c.res_disk);
    assert_eq!(home::bar_ink(c, false, 90), c.res_disk);
    assert_eq!(home::bar_ink(c, false, 91), c.accent_attention);
    assert_ne!(c.res_disk, c.fg_primary, "the bar is no longer white");
}

#[test]
fn home_bar_in_high_contrast_is_the_highlight_accent() {
    let t = Tokens::oled();
    let c = &t.color;
    assert_eq!(home::bar_ink(c, true, 40), c.accent_ui);
    assert_eq!(home::bar_ink(c, true, 99), c.accent_attention);
}
