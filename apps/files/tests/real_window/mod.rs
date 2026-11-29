//! The window over the real operations client and host, for the tests that prove a change on disk through the
//! window's own seam: the listing comes from the fake enumerator, every change goes through ops_ui::request to a
//! files.exe --role=ops of this build, fenced to the roots the test names (FILES_TEST_ROOT).
#![allow(dead_code)]

use std::rc::Rc;
use std::time::{Duration, Instant};

use files_engine::fakes::{self, Fakes, FT_2026_11_21};
use files_engine::format::Fmt;
use files_engine::host::TestHooks;
use files_engine::listing::WidePath;
use files_engine::ops_client::{OpsClient, OpsConfig, OpsError, OpsEvent, UndoRecord};
use files_engine::services::OpsService;
use files_engine::session::Session;
use files_engine::types::TypeNames;
use files_engine::window::{FilesScreen, Shared, WinKind, WinRec};
use oled_trust::frame::files::{Conflicts, ItemRef, Location, OpId};
use oled_ui::harness::Harness;
use oled_ui::{SizeL, Tokens, UiLang};

use super::common;
use super::common::temp::TempRoot;

/// The real client behind the window's seam.
pub struct RealOps(pub OpsClient);

impl OpsService for RealOps {
    fn copy(&self, items: &[ItemRef], dest: &WidePath) -> Result<OpId, OpsError> {
        self.0.copy(items, dest, Conflicts::AskSystem)
    }
    fn move_to(&self, items: &[ItemRef], dest: &WidePath) -> Result<OpId, OpsError> {
        self.0.move_to(items, dest, Conflicts::AskSystem)
    }
    fn recycle(&self, items: &[ItemRef]) -> Result<OpId, OpsError> {
        self.0.recycle(items)
    }
    fn delete_permanent(&self, items: &[ItemRef]) -> Result<OpId, OpsError> {
        self.0.delete_permanent(items)
    }
    fn rename(&self, item: &WidePath, to: &str) -> Result<OpId, OpsError> {
        self.0.rename(item, to)
    }
    fn new_folder(&self, parent: &WidePath, name: &str) -> Result<OpId, OpsError> {
        self.0.new_folder(parent, name)
    }
    fn undo(&self, rec: &UndoRecord) -> Result<OpId, OpsError> {
        self.0.undo(rec)
    }
    fn resume_rest(&self, of: OpId) -> Result<OpId, OpsError> {
        self.0.resume_rest(of)
    }
    fn cancel(&self, op: OpId) {
        self.0.cancel(op)
    }
    fn pause(&self, op: OpId, on: bool) {
        self.0.pause(op, on)
    }
    fn bring_forward(&self, op: OpId) {
        self.0.bring_forward(op)
    }
    fn ack_done(&self, of: OpId) {
        self.0.ack_done(of)
    }
    fn host_pid(&self) -> Option<u32> {
        self.0.host_pid()
    }
    fn drain(&self) -> Vec<OpsEvent> {
        self.0.drain()
    }
    fn shutdown(&self) {
        self.0.shutdown()
    }
}

pub struct Run {
    pub f: Fakes,
    pub shared: Rc<Shared>,
    pub h: Harness<FilesScreen>,
}

/// A window over `dir` listing `entries` (name, is a folder), with the real client: its host keeps its data in
/// `data` and is fenced to `fence` (a FILES_TEST_ROOT list); `no_ui` adds FOF_NOERRORUI to every operation (the
/// local tests), else the host runs with the production flags (the disposable job).
pub fn window(data: &TempRoot, dir: &WidePath, entries: &[(&str, bool)], fence: &str, no_ui: bool) -> Run {
    let f = Fakes::new();
    let rows: Vec<(&str, bool, u64, i64)> = entries.iter().map(|&(n, d)| (n, d, 100, FT_2026_11_21)).collect();
    f.enumr.queue(dir, fakes::listing(&rows));
    let mut env = common::hooks(data).env;
    env.retain(|(k, _)| !matches!(&**k, "FILES_TEST_ROOT" | "FILES_DATA_DIR" | "FILES_TEST_NO_UI"));
    if no_ui {
        env.push(("FILES_TEST_NO_UI".into(), "1".into()));
    }
    env.push(("FILES_TEST_ROOT".into(), fence.into()));
    let hooks = TestHooks { pipe_tag: Some(common::test_tag()), build_tag: None, env };
    let cfg = OpsConfig { exe: common::files_exe(), data_dir: data.at("data"), owner: 0, test: Some(hooks) };
    let mut services = f.services();
    services.ops = Rc::new(RealOps(OpsClient::new(cfg, f.hub.notifier())));
    let shared =
        Shared::new(std::sync::Arc::clone(&f.hub), services, UiLang::EN, Session::default(), TypeNames::empty());
    *shared.fmt.borrow_mut() = Rc::new(Fmt::fixed_en());
    assert_eq!(shared.new_win(), 1);
    let at = Location::Fs(dir.clone());
    shared.windows.borrow_mut().push(WinRec {
        win: 1,
        kind: WinKind::Main,
        wref: None,
        hwnd: None,
        location: Some(at.clone()),
    });
    let tab = shared.new_tab();
    let screen = FilesScreen::new(Rc::clone(&shared), 1, at, None, tab);
    let mut h = Harness::new(screen, SizeL { w: 800, h: 500 }, 96, Tokens::oled());
    h.render();
    f.pump(&mut h, 1);
    h.render();
    Run { f, shared, h }
}

impl Run {
    /// Pumps until the condition holds (the real helper answers on its own thread).
    pub fn until(&mut self, what: &str, mut ok: impl FnMut(&Run) -> bool) {
        let start = Instant::now();
        loop {
            self.f.pump(&mut self.h, 1);
            self.h.render();
            if ok(self) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "{what}: not within 60 s\n{}", self.h.a11y_dump());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Selects the row named `name` alone (Home, then Down until it is the focused one).
    pub fn select(&mut self, name: &str) {
        self.h.key("Home");
        for _ in 0..64 {
            let t = &self.h.screen().tabs().active().table;
            let focused = t.focused().and_then(|k| oled_ui::model::ListModel::row_of(t.model(), k));
            let label = focused.map(|r| oled_ui::model::ListModel::label(t.model(), r).to_string());
            if label.as_deref() == Some(name) {
                break;
            }
            self.h.key("Down");
        }
        self.h.render();
    }

    /// No operation runs and none waits.
    pub fn idle(&self) -> bool {
        self.shared.ops.borrow().running() == 0
    }
}

/// A path's child.
pub fn child(dir: &WidePath, name: &str) -> WidePath {
    dir.join(&name.encode_utf16().collect::<Vec<u16>>()).unwrap()
}
