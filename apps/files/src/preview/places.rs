//! Preview scenes of the sidebar's places and the status line: Quick access with the known folders, the pinned ones and a
//! hovered pin, This PC with drives (one nearly full, one not ready), the network places and the hand-offs, and the
//! status line with a selection, a drive's capacity and a running operation. Made-up names and drives.

use std::rc::Rc;

use oled_trust::frame::files::{Location, OpEvt, OpId, OpKind};
use oled_ui::harness::Harness;
use oled_ui::host::Caption;
use oled_ui::{PointL, SizeL};

use super::fixtures::{self, settle};
use super::{Cells, Scene};
use crate::drives::{DriveInfo, DriveKind};
use crate::fakes::Fakes;
use crate::format::Fmt;
use crate::knownfolders::{KnownFolders, KnownName};
use crate::msg::{Fwd, Msg};
use crate::ops_client::OpsEvent;
use crate::options::FilesOptions;
use crate::sidebar::{days_from_civil, key_of};
use crate::window::FilesScreen;

const SIZE: SizeL = SizeL { w: 1000, h: 860 };
/// A window narrow enough that the drive block and the selection give way in the status line.
const NARROW: SizeL = SizeL { w: 520, h: 600 };
const USER: &str = r"C:\made-up\user";
const PINS: [&str; 2] = [r"C:\made-up\projects", r"D:\made-up\media"];
const GB: u64 = 1_000_000_000;
/// The pin's tween and the chip's progress tween are over.
const SETTLED_MS: u32 = 300;

fn known() -> Vec<(KnownName, crate::listing::WidePath)> {
    [
        (KnownName::Desktop, "Desktop"),
        (KnownName::Downloads, "Downloads"),
        (KnownName::Documents, "Documents"),
        (KnownName::Pictures, "Pictures"),
        (KnownName::Music, "Music"),
        (KnownName::Videos, "Videos"),
    ]
    .into_iter()
    .map(|(n, d)| (n, fixtures::wp(&format!(r"{USER}\{d}"))))
    .collect()
}

/// A window open at `at` with every section filled: the six known folders, two pins, three drives (C: a third full,
/// D: at 95 %, E: not ready), a mapped drive and a recent network place.
fn window(fakes: &Fakes, fmt: Fmt, at: &str) -> FilesScreen {
    fakes.options.set(FilesOptions { pins: PINS.iter().map(|p| p.to_string()).collect(), ..FilesOptions::default() });
    fakes.enumr.queue(&fixtures::wp(at), fixtures::documents());
    let shared = fakes.shared(fmt.lang());
    *shared.fmt.borrow_mut() = Rc::new(fmt);
    *shared.known.borrow_mut() = Rc::new(KnownFolders::new(known(), Some(b'C')));
    crate::drives::scan(&shared);
    shared
        .session
        .borrow_mut()
        .network_recent
        .push((r"\\made-up-server\projects".into(), days_from_civil(2026, 11, 21)));
    let tab = shared.new_tab();
    let mut s = FilesScreen::new(shared, 1, Location::Fs(fixtures::wp(at)), None, tab);
    for p in PINS {
        s.side.seed_exists(&fixtures::wp(p), true);
    }
    for (_, p) in known() {
        s.side.seed_exists(&p, true);
    }
    s
}

/// The drives of the story, put in after the made-up scan's own answers have come: C: a third full, D: at 95 %, E: not
/// ready.
fn tune_drives(h: &mut Harness<FilesScreen>) {
    let shared = Rc::clone(h.screen().shared());
    {
        let mut d = shared.drives.borrow_mut();
        let fixed = |letter, label: &str, free, total| DriveInfo {
            letter,
            label: Some(label.to_string()),
            kind: DriveKind::Fixed,
            free: Some(free),
            total: Some(total),
            ready: true,
        };
        d.set(fixed(b'C', "System", 640 * GB, 1_990 * GB));
        d.set(fixed(b'D', "Data", 50 * GB, 1_000 * GB));
        d.set(DriveInfo { letter: b'E', label: None, kind: DriveKind::Optical, free: None, total: None, ready: false });
    }
    h.send(Box::new(Msg::Fwd(Fwd::Bump)));
    h.render();
}

/// The first frame, the drives of the story and the listing.
fn settled(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    tune_drives(h);
}

fn in_documents(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    window(fakes, fmt, &format!(r"{USER}\Documents"))
}

fn on_data(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    window(fakes, fmt, PINS[1])
}

/// One file selected: the line counts it and its size.
fn selected(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settled(h, fakes);
    h.key("Home").key("Down").key("Down").key("Down").key("Down");
    h.render();
}

/// The pointer on a pinned folder: its plate and its trailing pin show.
fn hovered_pin(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settled(h, fakes);
    let key = key_of(0, "pin", PINS[0]);
    let side = &h.screen().side;
    let (rect, pane) = (side.entry_rect(key).expect("the pin is shown"), side.pane());
    // The pane is 224 logical px wide, so its physical width gives the scale.
    let to_l = |v: i32| (i64::from(v) * 224 / i64::from(pane.w())) as i32;
    let at = PointL { x: to_l(rect.l + rect.w() / 3), y: to_l((rect.t + rect.b) / 2) };
    h.hover(at);
    h.advance(SETTLED_MS);
    h.render();
}

/// A delete running while one file is selected.
fn running(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    selected(h, fakes);
    fakes.ops.emit(OpsEvent::Evt(OpEvt::Started {
        op: OpId(7),
        kind: OpKind::DeletePermanent,
        items: 2_000,
        bytes: 0,
    }));
    fakes.ops.emit(OpsEvent::Evt(OpEvt::Progress {
        op: OpId(7),
        done: 1_240,
        total: 2_000,
        bps: 0,
        current: "".into(),
    }));
    fakes.pump(h, 1);
    h.advance(SETTLED_MS);
    h.render();
}

fn scene(
    name: &'static str,
    cells: Cells,
    build: fn(&Fakes, Fmt) -> FilesScreen,
    script: fn(&mut Harness<FilesScreen>, &Fakes),
) -> Scene {
    Scene { name, size: SIZE, cells, caption: Caption::System, build, script }
}

/// This file's scenes.
pub fn scenes() -> Vec<Scene> {
    vec![
        scene("places", Cells::Full12, in_documents, selected),
        scene("places_hover", Cells::Four, in_documents, hovered_pin),
        scene("places_full_drive", Cells::Four, on_data, settled),
        scene("places_status_op", Cells::Four, in_documents, running),
        Scene { size: NARROW, ..scene("places_status_narrow", Cells::Four, in_documents, running) },
    ]
}
