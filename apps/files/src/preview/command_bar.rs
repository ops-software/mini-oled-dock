//! Preview scenes of the address row and command bar: the window at three widths, each menu open, the tooltip of
//! a disabled button, the keyboard focus on Rename with its tooltip, and the hover hint of a row.

use std::rc::Rc;

use oled_ui::harness::Harness;
use oled_ui::host::Caption;
use oled_ui::{CommandId, PointL, SizeL};

use super::fixtures::{self, settle, ROOT};
use super::{Cells, Scene};
use crate::fakes::Fakes;
use crate::format::Fmt;
use crate::keys::Cmd;
use crate::toolbar;
use crate::toolmenus::{btn, DockLink};
use crate::window::FilesScreen;

/// A dock that is, or is not, running; nothing is posted.
struct FakeDock(bool);

impl DockLink for FakeDock {
    fn running(&self) -> bool {
        self.0
    }

    fn open_appearance(&self) -> bool {
        self.0
    }
}

fn documents(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    fakes.enumr.queue(&fixtures::wp(ROOT), fixtures::documents());
    fixtures::open(fakes, fmt, ROOT)
}

/// The folder is one where files may change (a test or live root), and a dock runs.
fn live(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    let s = documents(fakes, fmt);
    s.toolbar().force_changes(Some(true));
    *s.shared().dock.borrow_mut() = Rc::new(FakeDock(true));
    s
}

/// The folder is a real one (files may not change) and no dock runs: what a first start shows.
fn real(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    let s = documents(fakes, fmt);
    s.toolbar().force_changes(Some(false));
    *s.shared().dock.borrow_mut() = Rc::new(FakeDock(false));
    s
}

/// The physical px of the render to the logical px the harness takes.
fn at(h: &mut Harness<FilesScreen>, width: i32, r: oled_ui::RectP) -> PointL {
    let scale = f64::from(h.render().w) / f64::from(width);
    let logical = |px: i32| (f64::from(px) / scale).round() as i32;
    PointL { x: logical((r.l + r.r) / 2), y: logical((r.t + r.b) / 2) }
}

/// Clicks the bar's button `id` at the centre of its own rect.
pub fn click_command(h: &mut Harness<FilesScreen>, width: i32, id: u32) {
    let r = h.screen().toolbar().bar().rect_of(CommandId(id));
    if let Some(r) = r {
        let p = at(h, width, r);
        h.click(p);
    }
    h.render();
}

/// Moves the keyboard focus to the bar's node `target`: Tab to the bar's one stop, then the arrows.
fn focus_node(h: &mut Harness<FilesScreen>, target: Option<oled_ui::NodeId>) {
    h.render();
    let Some(target) = target else { return };
    for _ in 0..24 {
        if h.focused() == Some(target) {
            return;
        }
        let on_bar = h.focused().is_some_and(|n| n.owner() == target.owner());
        h.key(if on_bar { "Right" } else { "Tab" });
        h.render();
    }
}

/// The More button: focused with the keys, opened with Enter.
pub fn open_more(h: &mut Harness<FilesScreen>) {
    let target = toolbar::more_node(h.screen());
    focus_node(h, target);
    h.key("Enter");
    h.render();
}

fn open_button(h: &mut Harness<FilesScreen>, width: i32, id: u32) {
    h.render();
    click_command(h, width, id);
}

const WIDE: SizeL = SizeL { w: 1280, h: 720 };
const MIDDLE: SizeL = SizeL { w: 900, h: 600 };
const NARROW: SizeL = SizeL { w: 640, h: 480 };

fn scene(
    name: &'static str,
    size: SizeL,
    cells: Cells,
    build: fn(&Fakes, Fmt) -> FilesScreen,
    script: fn(&mut Harness<FilesScreen>, &Fakes),
) -> Scene {
    Scene { name, size, cells, caption: Caption::System, build, script }
}

fn wide(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    h.key("Home").key("Down").key("Down");
    h.render();
}

fn middle(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    wide(h, fakes);
}

fn narrow(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    wide(h, fakes);
}

fn nothing_selected(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    h.render();
}

fn menu_new(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    open_button(h, MIDDLE.w, btn::NEW);
}

fn menu_sort(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    open_button(h, MIDDLE.w, btn::SORT);
}

fn menu_view(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    open_button(h, MIDDLE.w, btn::VIEW);
}

fn menu_more(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    open_more(h);
}

/// More at 640: the buttons that folded are its first rows.
fn menu_more_narrow(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    open_more(h);
}

/// Paste is off while the clipboard commands wait for their switch: its tooltip says so.
fn tip_disabled(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    h.screen_mut().toolbar_mut().preview_tip(Some(CommandId(Cmd::Paste as u32)));
    h.render();
}

/// The keyboard focus on Rename, with its tooltip.
fn focus_rename(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    h.key("Home").key("Down").key("Down");
    h.render();
    let target = toolbar::command_node(h.screen(), Cmd::Rename as u32);
    focus_node(h, target);
    h.screen_mut().toolbar_mut().preview_tip(Some(CommandId(Cmd::Rename as u32)));
    h.render();
}

/// The pointer rests on a row: after the hover delay its hint shows after the name.
fn hover_hint(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    let r = h.screen().tabs().active().table.row_rect(1);
    if let Some(r) = r {
        let p = at(h, MIDDLE.w, r);
        h.hover(p);
        h.advance(600);
    }
    h.render();
}

/// This file's scenes.
pub fn scenes() -> Vec<Scene> {
    vec![
        scene("cmdbar_wide", WIDE, Cells::Full12, live, wide),
        scene("cmdbar_middle", MIDDLE, Cells::Four, live, middle),
        scene("cmdbar_narrow", NARROW, Cells::Four, live, narrow),
        scene("cmdbar_alpha", MIDDLE, Cells::Four, real, nothing_selected),
        scene("cmdbar_menu_new", MIDDLE, Cells::Four, live, menu_new),
        scene("cmdbar_menu_sort", MIDDLE, Cells::Four, live, menu_sort),
        scene("cmdbar_menu_view", MIDDLE, Cells::Four, live, menu_view),
        scene("cmdbar_menu_more", MIDDLE, Cells::Four, live, menu_more),
        scene("cmdbar_menu_more_nodock", MIDDLE, Cells::Four, real, menu_more),
        scene("cmdbar_menu_more_narrow", NARROW, Cells::Four, live, menu_more_narrow),
        scene("cmdbar_tip_disabled", MIDDLE, Cells::Four, real, tip_disabled),
        scene("cmdbar_focus_rename", MIDDLE, Cells::Four, live, focus_rename),
        scene("cmdbar_hover_hint", MIDDLE, Cells::Full12, live, hover_hint),
    ]
}
