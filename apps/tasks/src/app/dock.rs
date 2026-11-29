//! The dock as Tasks reaches it: whether a dock runs and a request that it open its Settings on a page (the accent colour
//! item of the Settings menu opens Appearance). A trait so that scenes and tests run without a dock, and a recorder
//! that keeps what was asked.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use oled_sys::docklink::{self, SettingsPage};

/// What the window asks of the dock.
pub trait DockLink: Send + Sync {
    /// True while the dock of this suite runs.
    fn running(&self) -> bool;
    /// Asks the dock to open its Settings on `page`; true once the request is posted.
    fn open_settings(&self, page: SettingsPage) -> bool;
}

/// The real dock: oled_sys::docklink.
pub struct Win32Dock;

impl DockLink for Win32Dock {
    fn running(&self) -> bool {
        docklink::dock_running()
    }

    fn open_settings(&self, page: SettingsPage) -> bool {
        docklink::open_dock_settings(page)
    }
}

/// A dock that is there or not as the test says, and remembers every request.
pub struct RecordingDock {
    running: AtomicBool,
    asked: Mutex<Vec<SettingsPage>>,
}

impl Default for RecordingDock {
    fn default() -> RecordingDock {
        RecordingDock::new(true)
    }
}

impl RecordingDock {
    pub fn new(running: bool) -> RecordingDock {
        RecordingDock { running: AtomicBool::new(running), asked: Mutex::new(Vec::new()) }
    }

    pub fn set_running(&self, on: bool) {
        self.running.store(on, Ordering::SeqCst);
    }

    /// The pages asked for, in order.
    pub fn asked(&self) -> Vec<SettingsPage> {
        self.asked.lock().map(|v| v.clone()).unwrap_or_default()
    }
}

impl DockLink for RecordingDock {
    fn running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    fn open_settings(&self, page: SettingsPage) -> bool {
        if !self.running() {
            return false;
        }
        if let Ok(mut v) = self.asked.lock() {
            v.push(page);
        }
        true
    }
}
