//! Preview scenes of the details pane: a file, a program with its Windows icon at 48 px, a folder, nothing selected,
//! several items with folders among them, a long name, the pane switched off, a window too narrow for it, the keyboard
//! on it and the View menu that switches it.

use std::rc::Rc;

use oled_trust::frame::files::{ItemRef, Pixels, ShellEvt, ShellReq};
use oled_ui::harness::Harness;
use oled_ui::host::Caption;
use oled_ui::SizeL;

use super::command_bar::click_command;
use super::fixtures::{self, settle, ROOT};
use super::{Cells, Scene};
use crate::drives::{DriveInfo, DriveKind};
use crate::fakes::Fakes;
use crate::format::Fmt;
use crate::options::FilesOptions;
use crate::shell_client::ShellReply;
use crate::toolmenus::btn;
use crate::window::FilesScreen;

const WIDE: SizeL = SizeL { w: 1280, h: 720 };
const MIDDLE: SizeL = SizeL { w: 900, h: 600 };

/// The rows of fixtures::documents(), in the order the list shows them (the hidden file is not listed).
const INVOICES: usize = 0;
const PROJECTS: usize = 2;
const REPORT_V3: usize = 7;
const SETUP: usize = 8;

fn documents(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    fakes.enumr.queue(&fixtures::wp(ROOT), fixtures::documents());
    let s = fixtures::open(fakes, fmt, ROOT);
    s.shared().drives.borrow_mut().set(DriveInfo {
        letter: b'C',
        label: Some("System".into()),
        kind: DriveKind::Fixed,
        free: Some(412_000_000_000),
        total: Some(1_810_000_000_000),
        ready: true,
    });
    s
}

fn documents_off(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    fakes.options.set(FilesOptions { details_pane: false, ..FilesOptions::default() });
    documents(fakes, fmt)
}

/// The list's first row, then `n` rows down.
fn pick(h: &mut Harness<FilesScreen>, n: usize) {
    h.key("Home");
    for _ in 0..n {
        h.key("Down");
    }
    h.render();
}

fn file(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    pick(h, REPORT_V3);
}

fn folder(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    pick(h, PROJECTS);
}

fn nothing(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    h.screen_mut().pane_mut().force_folder_time(Some(fixtures::NOW - 3 * 24 * 600_000_000 * 60));
    h.render();
}

/// A folder and two files.
fn several(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    pick(h, PROJECTS);
    h.key("Shift+Down").key("Shift+Down");
    h.render();
}

/// A folder with one file whose name runs past three lines.
fn long_listing(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    let name = "contract draft for the apartment on the long street 07 with every annex, the signatures of everyone \
                and the notes of the notary, final version after the last review of the board.docx";
    let rows = [(name, false, 48_500u64, fixtures::NOW - 14 * 24 * 600_000_000 * 60)];
    fakes.enumr.queue(&fixtures::wp(ROOT), crate::fakes::listing(&rows));
    fixtures::open(fakes, fmt, ROOT)
}

fn long_name(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    pick(h, 0);
}

fn focused(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    pick(h, REPORT_V3);
    h.key("F6");
    h.render();
}

fn view_menu(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    pick(h, REPORT_V3);
    click_command(h, WIDE.w, btn::VIEW);
}

/// A made-up program icon: a soft square, premultiplied BGRA.
fn made_up_icon(side: u16) -> Pixels {
    let n = usize::from(side);
    let mut bgra = Vec::with_capacity(n * n * 4);
    for y in 0..n {
        for x in 0..n {
            let inside = x >= n / 8 && x < n - n / 8 && y >= n / 8 && y < n - n / 8;
            let (b, g, r, a) = if inside { (230u32, 150 + (y * 90 / n) as u32, 60, 255u32) } else { (0, 0, 0, 0) };
            bgra.extend_from_slice(&[b as u8, g as u8, r as u8, a as u8]);
        }
    }
    Pixels { w: side, h: side, bgra: bgra.into_boxed_slice() }
}

/// The program: the host is warm, the pane asks for its Windows icon, and the answer comes back.
fn program(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    let shared = Rc::clone(h.screen().shared());
    shared.first_frame_done.set(true);
    shared.host_warm.set(true);
    pick(h, SETUP - 1);
    h.key("Down").key("Up").key("Down");
    let want = ItemRef::Path(fixtures::wp(&format!(r"{ROOT}\setup-tool-1.4.2.exe")));
    // The pane's own request is the one for a single item at the largest size (the rows ask at their row size).
    let asked = fakes
        .shell
        .requests()
        .into_iter()
        .filter_map(|r| match r {
            ShellReq::Icons { req, gen, items, px } if items == [want.clone()] => Some((req, gen, px)),
            _ => None,
        })
        .max_by_key(|(_, _, px)| *px);
    if let Some((req, gen, px)) = asked {
        fakes.shell.reply(ShellReply::Evt(ShellEvt::Icon { req, gen, index: 0, px: made_up_icon(px) }));
        fakes.pump(h, 1);
    }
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
    let _ = INVOICES;
    vec![
        scene("details_file", WIDE, Cells::Full12, documents, file),
        scene("details_program", WIDE, Cells::Four, documents, program),
        scene("details_folder", WIDE, Cells::Four, documents, folder),
        scene("details_none", WIDE, Cells::Four, documents, nothing),
        scene("details_several", WIDE, Cells::Four, documents, several),
        scene("details_long_name", WIDE, Cells::Four, long_listing, long_name),
        scene("details_focus", WIDE, Cells::Four, documents, focused),
        scene("details_off", WIDE, Cells::Four, documents_off, file),
        scene("details_narrow", MIDDLE, Cells::Four, documents, file),
        scene("details_view_menu", WIDE, Cells::Four, documents, view_menu),
    ]
}
