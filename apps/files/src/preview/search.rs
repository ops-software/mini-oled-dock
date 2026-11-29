//! Preview scenes of the search in the open folder, the Filter menu and the page states: the empty field, the
//! matches, nothing found, the narrow window's icon and its open field, the Filter menu and the folder narrowed by a
//! family, and the empty, denied, offline and loading pages.

use oled_ui::harness::Harness;
use oled_ui::host::Caption;
use oled_ui::{CommandId, SizeL};

use super::command_bar::click_command;
use super::fixtures::{self, settle, ROOT};
use super::{Cells, Scene};
use crate::fakes::Fakes;
use crate::format::Fmt;
use crate::listing::EnumError;
use crate::toolmenus::btn;
use crate::window::FilesScreen;

const MIDDLE: SizeL = SizeL { w: 900, h: 600 };
const WIDE: SizeL = SizeL { w: 1280, h: 720 };
const NARROW: SizeL = SizeL { w: 640, h: 480 };
const STATE: SizeL = SizeL { w: 900, h: 560 };

fn documents(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    fakes.enumr.queue(&fixtures::wp(ROOT), fixtures::documents());
    fixtures::open(fakes, fmt, ROOT)
}

/// What the field holds is applied after the debounce, and the list is drawn again.
fn typed(h: &mut Harness<FilesScreen>, fakes: &Fakes, text: &str) {
    settle(h, fakes);
    h.key("Ctrl+F");
    h.type_text(text);
    h.advance(200);
    h.render();
}

fn empty_field(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
}

fn focused_field(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    h.key("Ctrl+F");
    h.render();
}

fn matches(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    typed(h, fakes, "REPORT");
}

fn no_match(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    typed(h, fakes, "preventivo");
}

fn narrow_icon(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
}

fn narrow_open(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    typed(h, fakes, "rep");
}

/// Whether the bar still shows the Filter button (a narrow cell folds it into More).
fn filter_shown(h: &Harness<FilesScreen>) -> bool {
    h.screen().toolbar().bar().rect_of(CommandId(btn::FILTER)).is_some()
}

fn filter_menu(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    click_command(h, WIDE.w, btn::FILTER);
}

/// Documents checked in the Filter menu: the button is on and the status line says so.
fn filter_on(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    click_command(h, WIDE.w, btn::FILTER);
    if filter_shown(h) {
        h.key("Down").key("Down").key("Enter");
    }
    h.render();
    h.advance(200);
    h.render();
}

fn page_empty(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    let dir = format!(r"{ROOT}\none");
    fakes.enumr.queue(&fixtures::wp(&dir), crate::fakes::listing(&[]));
    fixtures::open(fakes, fmt, &dir)
}

fn failing(fakes: &Fakes, fmt: Fmt, err: EnumError) -> FilesScreen {
    let dir = format!(r"{ROOT}\locked");
    fakes.enumr.queue_error(&fixtures::wp(&dir), err);
    fixtures::open(fakes, fmt, &dir)
}

fn page_denied(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    failing(fakes, fmt, EnumError::AccessDenied)
}

fn page_offline(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    failing(fakes, fmt, EnumError::Offline { waited_ms: 4_000 })
}

/// Nothing is queued: the listing never answers, and the sweep and its word show once 300 ms have gone.
fn page_loading(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    fixtures::open(fakes, fmt, r"C:\made-up\slow")
}

fn after_busy_delay(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    h.advance(350);
    h.render();
}

fn scene(
    name: &'static str,
    size: SizeL,
    cells: Cells,
    build: fn(&Fakes, Fmt) -> FilesScreen,
    script: fn(&mut Harness<FilesScreen>, &Fakes),
) -> Scene {
    Scene { name, size, cells, caption: Caption::System, build, script }
}

/// This file's scenes.
pub fn scenes() -> Vec<Scene> {
    vec![
        scene("search_empty", MIDDLE, Cells::Four, documents, empty_field),
        scene("search_focused", MIDDLE, Cells::Four, documents, focused_field),
        scene("search_matches", MIDDLE, Cells::Full12, documents, matches),
        scene("search_no_match", MIDDLE, Cells::Four, documents, no_match),
        scene("search_narrow_icon", NARROW, Cells::Four, documents, narrow_icon),
        scene("search_narrow_open", NARROW, Cells::Four, documents, narrow_open),
        scene("filter_menu", WIDE, Cells::Four, documents, filter_menu),
        scene("filter_on", WIDE, Cells::Four, documents, filter_on),
        scene("page_empty", STATE, Cells::Four, page_empty, settle),
        scene("page_denied", STATE, Cells::Full12, page_denied, settle),
        scene("page_offline", STATE, Cells::Four, page_offline, settle),
        scene("page_loading", STATE, Cells::Four, page_loading, after_busy_delay),
    ]
}
