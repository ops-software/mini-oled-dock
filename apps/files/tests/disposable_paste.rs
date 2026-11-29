//! Copy, Cut and Paste through the window's own seam, the system clipboard and the real operations host with the
//! production flags, on the throwaway volumes and share of CI's files-disposable job. From the first NTFS volume to
//! the second, to the FAT32 volume and to the SMB share: a copy and its undo, a cut and its undo. Windows' own conflict
//! dialog: cancelled (the destination is unchanged), then answered with Replace (the source's bytes). And a paste of
//! files placed on the clipboard the way File Explorer places them: the shell's data object of the items, with the
//! drop effect beside it. The facts go to disposable/paste.json, whatever the outcome. Never on a developer's PC:
//! every test starts with common::disposable().

mod common;
mod real_window;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::temp::TempRoot;
use files_engine::gate;
use files_engine::listing::WidePath;
use files_engine::ops_client::{OpsClient, OpsConfig, OpsEvent};
use oled_trust::frame::files::{Conflicts, ItemRef, OpEvt, OpId};
use oled_ui::harness::system_clipboard;
use real_window::{child, window, Run};
use serde_json::{json, Value};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IBindCtx, IDataObject, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{OleInitialize, OleSetClipboard, CF_HDROP};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationInvokePattern, IUIAutomationLegacyIAccessiblePattern, TreeScope_Subtree,
    UIA_ButtonControlTypeId, UIA_HyperlinkControlTypeId, UIA_InvokePatternId, UIA_LegacyIAccessiblePatternId,
    UIA_ListItemControlTypeId,
};
use windows::Win32::UI::Shell::BHID_DataObject;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{ILFree, IShellItemArray, SHCreateShellItemArrayFromIDLists, SHParseDisplayName};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, HWND_MESSAGE,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE,
};

/// The legs of the copies and moves: (source volume, destination volume), both NTFS volumes either way.
const LEGS: [(&str, &str); 4] = [
    ("FILES_DISP_QUOTA", "FILES_DISP_NUKE"),
    ("FILES_DISP_NUKE", "FILES_DISP_QUOTA"),
    ("FILES_DISP_QUOTA", "FILES_DISP_FAT"),
    ("FILES_DISP_QUOTA", "FILES_DISP_UNC"),
];
const VARS: [&str; 4] = ["FILES_DISP_QUOTA", "FILES_DISP_NUKE", "FILES_DISP_FAT", "FILES_DISP_UNC"];

/// The system clipboard is one for the whole session: the tests of this file take turns.
static CLIPBOARD: Mutex<()> = Mutex::new(());

/// One row of disposable/paste.json (the file gathers the rows of every test of this file).
fn record(key: &str, row: Value) -> PathBuf {
    let at = common::temp::target_dir().join("disposable").join("paste.json");
    let mut all: serde_json::Map<String, Value> =
        std::fs::read(&at).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    all.insert(key.into(), row);
    common::temp::artifact("disposable/paste.json", Value::Object(all).to_string().as_bytes())
}

fn var(k: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| panic!("{k} is set by files-disposable.ps1 -Setup"))
}

fn exists(p: &WidePath) -> bool {
    Path::new(&p.to_string_lossy()).exists()
}

fn read(p: &WidePath) -> Vec<u8> {
    std::fs::read(p.to_string_lossy()).unwrap_or_default()
}

fn wp(p: &Path) -> WidePath {
    WidePath::parse(&p.to_string_lossy()).unwrap()
}

/// Waits for `op` of a setup client.
fn finish(c: &OpsClient, op: OpId) {
    let start = Instant::now();
    loop {
        let done = c.drain().into_iter().any(
            |e| matches!(e, OpsEvent::Evt(OpEvt::Finished { op: o, .. } | OpEvt::Refused { op: o, .. }) if o == op),
        );
        if done {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "the setup operation did not end");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A fresh folder on the volume holding `files`, made through a host of its own (the tests never write outside a
/// TempRoot themselves).
fn seed(data: &TempRoot, volume: &str, files: &[(&str, &[u8])]) -> WidePath {
    let src = TempRoot::new("disp_paste_seed");
    let items: Vec<ItemRef> = files.iter().map(|(n, b)| ItemRef::Path(wp(&src.file(n, b)))).collect();
    let mut env = common::hooks(data).env;
    env.retain(|(k, _)| &**k != "FILES_TEST_ROOT" && &**k != "FILES_DATA_DIR");
    env.push(("FILES_TEST_ROOT".into(), format!("{};{volume}", src.path().display()).into()));
    let hooks = files_engine::host::TestHooks { pipe_tag: Some(common::test_tag()), build_tag: None, env };
    let cfg = OpsConfig { exe: common::files_exe(), data_dir: data.at("seed-data"), owner: 0, test: Some(hooks) };
    let c = OpsClient::new(cfg, Arc::new(|| {}));
    let base = WidePath::parse(volume).unwrap();
    let name = format!("mod-files-paste-{}", common::test_tag());
    finish(&c, c.new_folder(&base, &name).unwrap());
    let dir = child(&base, &name);
    if !items.is_empty() {
        finish(&c, c.copy(&items, &dir, Conflicts::ReplaceAll).unwrap());
    }
    c.shutdown();
    assert!(exists(&dir), "the folder is on {volume}");
    dir
}

/// A message-only window of this thread: the clipboard's owner while a window of the test writes it (never a null
/// owner).
fn owner() -> isize {
    // SAFETY: a message-only STATIC window of this thread, never shown.
    let h = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
    };
    h.expect("a message-only window").0 as isize
}

/// The window over `dir` with the production flags and the system clipboard; it looks at the clipboard once.
fn open(data: &TempRoot, dir: &WidePath, names: &[&str], fence: &str, owner: isize) -> Run {
    let entries: Vec<(&str, bool)> = names.iter().map(|n| (*n, false)).collect();
    let mut r = window(data, dir, &entries, fence, false);
    r.h.use_clipboard(Some(system_clipboard(owner)));
    r.h.set_active(false).set_active(true);
    r.h.render();
    r
}

/// CF_HDROP is on the system clipboard.
fn clipboard_has_files() -> bool {
    // SAFETY: no precondition.
    unsafe { IsClipboardFormatAvailable(CF_HDROP.0.into()) }.is_ok()
}

/// The visible dialogs of process `pid`: classes #32770 and OperationStatusWindow.
fn dialogs_of(pid: u32) -> Vec<HWND> {
    windows_of(pid, true)
}

/// The visible top-level windows of process `pid`; only the dialog classes when `dialogs`. The host shows no window of
/// its own, so each is one of the shell's (its operation window, a question about a collision).
fn windows_of(pid: u32, dialogs: bool) -> Vec<HWND> {
    struct Find {
        pid: u32,
        dialogs: bool,
        found: Vec<HWND>,
    }
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        // SAFETY: `lparam` is the address of the Find below, alive for the enumeration.
        let f = unsafe { &mut *(lparam.0 as *mut Find) };
        let mut pid = 0u32;
        // SAFETY: a window handle the enumeration passes; `pid` is writable.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        let mut class = [0u16; 64];
        // SAFETY: as above; the buffer is writable.
        let n = unsafe { GetClassNameW(hwnd, &mut class) } as usize;
        // SAFETY: as above.
        let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
        let class = String::from_utf16_lossy(&class[..n]);
        if pid == f.pid && visible && (!f.dialogs || class == "#32770" || class == "OperationStatusWindow") {
            f.found.push(hwnd);
        }
        true.into()
    }
    let mut f = Find { pid, dialogs, found: Vec::new() };
    // SAFETY: the callback only writes into `f`, which outlives the call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(std::ptr::from_mut(&mut f) as isize)) };
    f.found
}

/// Cancels every dialog of the host (WM_CLOSE). True when there was one.
fn cancel(pid: u32) -> bool {
    let found = dialogs_of(pid);
    for h in &found {
        // SAFETY: a dialog of our own child host, on the throwaway runner only.
        let _ = unsafe { PostMessageW(Some(*h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
    !found.is_empty()
}

/// The names of the elements in the host's windows the last time replace looked and found nothing to press (the
/// failure message shows them).
static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn seen() -> Vec<String> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Presses "Replace the file in the destination" in Windows' conflict dialog of the host, through UI Automation, on a
/// thread of its own in the multithreaded apartment (where UI Automation's clients belong: the test's thread is an
/// STA for the clipboard). True when it was found and pressed.
fn replace(pid: u32) -> bool {
    std::thread::spawn(move || {
        // SAFETY: this new thread's COM, in the multithreaded apartment, ended once before the thread ends.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let pressed = replace_in(pid);
        // SAFETY: as above.
        unsafe { CoUninitialize() };
        pressed
    })
    .join()
    .unwrap_or(false)
}

/// How the control that replaces is named in the conflict dialogs of the Windows versions the runners have.
const REPLACE_NAMES: [&str; 6] =
    ["replace", "sostituisci", "copy and replace", "move and replace", "copia e sostituisci", "sposta e sostituisci"];

/// Every visible window of the host, each element of it: the first whose name starts with Replace (Sostituisci), the
/// dialog's own title aside, is invoked, or given its default action when it is a button, a link or a list item.
fn replace_in(pid: u32) -> bool {
    let pressable = [UIA_ButtonControlTypeId, UIA_HyperlinkControlTypeId, UIA_ListItemControlTypeId];
    let mut names = Vec::new();
    // SAFETY: COM is initialised on this thread (replace); every call reads the host's windows, and the one action is
    // a press in a dialog of our own child host, on the throwaway runner only.
    unsafe {
        let Ok(uia) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) else {
            return false;
        };
        let Ok(all) = uia.CreateTrueCondition() else { return false };
        for h in windows_of(pid, false) {
            let Ok(el) = uia.ElementFromHandle(h) else { continue };
            let Ok(found) = el.FindAll(TreeScope_Subtree, &all) else { continue };
            for i in 0..found.Length().unwrap_or(0) {
                let Ok(e) = found.GetElement(i) else { continue };
                let name = e.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                let name = name.trim();
                if !name.is_empty() && names.len() < 80 {
                    names.push(name.to_string());
                }
                let lower = name.to_lowercase();
                let title = lower.starts_with("replace or skip") || lower.starts_with("sostituisci o ignora");
                if title || !REPLACE_NAMES.iter().any(|p| lower.starts_with(*p)) {
                    continue;
                }
                if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                    if p.Invoke().is_ok() {
                        return true;
                    }
                }
                let kind = e.CurrentControlType().ok();
                if !kind.is_some_and(|k| pressable.contains(&k)) {
                    continue;
                }
                let legacy =
                    e.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId);
                if legacy.is_ok_and(|p| p.DoDefaultAction().is_ok()) {
                    return true;
                }
            }
        }
    }
    *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = names;
    false
}

/// Pumps until `ok`, answering every Windows question of the host with `answer`; whether one came.
fn until_answering(r: &mut Run, what: &str, answer: fn(u32) -> bool, mut ok: impl FnMut(&Run) -> bool) -> bool {
    let start = Instant::now();
    let mut asked = false;
    loop {
        r.f.pump(&mut r.h, 1);
        r.h.render();
        let waiting = r.shared.ops.borrow().rows().iter().any(|row| row.needs_input);
        if waiting {
            if let Some(pid) = r.shared.services.ops.host_pid() {
                asked |= answer(pid);
            }
        }
        if ok(r) {
            return asked;
        }
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "{what}: not within 120 s\n{}\nthe host's windows held: {:?}",
            r.h.a11y_dump(),
            seen()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// An undo's row whose failures name each of `names` (the window says which items stayed, and why).
fn undo_failed_on(r: &Run, names: &[&str]) -> bool {
    let m = r.shared.ops.borrow();
    let named = |row: &files_engine::ops_ui::OpRow, n: &str| {
        row.failures
            .iter()
            .any(|(p, _)| p.file_name().is_some_and(|f| String::from_utf16_lossy(f).eq_ignore_ascii_case(n)))
    };
    m.rows().iter().filter(|row| row.undo_of.is_some()).any(|row| names.iter().all(|n| named(row, n)))
}

/// The files of the shell's data object for `paths` on the clipboard with their drop effect, as File Explorer's Copy
/// (`cut` false) and Cut put them.
fn place_as_file_explorer(paths: &[PathBuf], cut: bool) {
    // SAFETY: COM and OLE are initialised on this thread; every PIDL is freed after the array holds its own copies;
    // the effect's memory goes to the data object (release true).
    unsafe {
        let mut pidls: Vec<*mut ITEMIDLIST> = Vec::new();
        for p in paths {
            let wide: Vec<u16> = p.as_os_str().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
            let mut pidl = std::ptr::null_mut();
            SHParseDisplayName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>, &mut pidl, 0, None).expect("a PIDL");
            pidls.push(pidl);
        }
        let consts: Vec<*const ITEMIDLIST> = pidls.iter().map(|p| p.cast_const()).collect();
        let items: IShellItemArray = SHCreateShellItemArrayFromIDLists(&consts).expect("the items");
        for p in pidls {
            ILFree(Some(p.cast_const()));
        }
        let data: IDataObject = items.BindToHandler(None::<&IBindCtx>, &BHID_DataObject).expect("the data object");
        let format = RegisterClipboardFormatW(w!("Preferred DropEffect"));
        let mem = GlobalAlloc(GMEM_MOVEABLE, 4).expect("memory");
        let effect: u32 = if cut { 2 } else { 5 };
        let dst = GlobalLock(mem) as *mut u8;
        std::ptr::copy_nonoverlapping(effect.to_le_bytes().as_ptr(), dst, 4);
        let _ = GlobalUnlock(mem);
        let fe = FORMATETC {
            cfFormat: format as u16,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        let medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: mem },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        };
        data.SetData(&fe, &medium, true).expect("the drop effect");
        OleSetClipboard(&data).expect("the clipboard");
    }
}

fn ole() {
    // SAFETY: this test thread's OLE (an STA); called once per test, before any clipboard or COM call.
    let _ = unsafe { OleInitialize(None) };
}

fn fence(data: &TempRoot, volumes: &[String]) -> String {
    std::iter::once(data.path().display().to_string()).chain(volumes.iter().cloned()).collect::<Vec<_>>().join(";")
}

/// The record of the switch being off: the window refuses with the not-available notice and the clipboard stays.
fn switch_off(data: &TempRoot, dir: &WidePath, fence: &str, owner: isize) -> Value {
    let mut a = open(data, dir, &["notes.txt"], fence, owner);
    a.h.key("Ctrl+A").key("Ctrl+C");
    a.h.render();
    let notice = a.h.a11y_dump().contains("Not available in this alpha");
    json!({"gate": "off", "notice": notice, "clipboard_written": clipboard_has_files()})
}

/// A copy, then a cut, from `src` (notes.txt, plan.txt) to two fresh folders of `volume`, each undone.
fn to_volume(data: &TempRoot, src: &WidePath, volume: &str, fence: &str, owner: isize) -> Value {
    let (copy_dir, cut_dir) = (seed(data, volume, &[]), seed(data, volume, &[]));
    let (notes, plan) = (child(src, "notes.txt"), child(src, "plan.txt"));
    let (before_notes, before_plan) = (read(&notes), read(&plan));
    // Copy in one window, Paste in another, through the system clipboard.
    let mut a = open(data, src, &["notes.txt", "plan.txt"], fence, owner);
    a.h.key("Ctrl+A").key("Ctrl+C");
    assert!(clipboard_has_files(), "Copy put files on the clipboard");
    let mut b = open(data, &copy_dir, &[], fence, owner);
    b.h.key("Ctrl+V");
    let (c_notes, c_plan) = (child(&copy_dir, "notes.txt"), child(&copy_dir, "plan.txt"));
    let asked_copy = until_answering(&mut b, "the copy", cancel, |r| r.idle() && exists(&c_notes) && exists(&c_plan));
    let copied = read(&c_notes) == before_notes && read(&c_plan) == before_plan;
    b.until("the copy's undo record", |r| r.shared.undo.borrow().len() == 1);
    b.h.key("Ctrl+Z");
    let undo_asked = until_answering(&mut b, "the copy's undo", cancel, |r| r.idle());
    let copies_gone = !exists(&c_notes) && !exists(&c_plan);
    // A destination whose Recycle Bin this user turned off (NukeOnDelete): there the shell deletes a Recycle for good
    // without a question, so the host leaves each copy where it is and fails it, as disposable_recycle_classes records
    // for a Del. Recycling the copies does not apply; nothing may go without a question: both stay, byte for byte, and
    // the undo names both.
    let bin_off = files_engine::ops::classify::bin_turned_off(&copy_dir);
    let copies_kept = read(&c_notes) == before_notes && read(&c_plan) == before_plan;
    let undo_named = undo_failed_on(&b, &["notes.txt", "plan.txt"]);
    b.shared.services.ops.shutdown();
    // Cut and Paste: moved, the clipboard emptied, then moved back.
    a.h.key("Ctrl+A").key("Ctrl+X");
    let mut m = open(data, &cut_dir, &[], fence, owner);
    m.h.key("Ctrl+V");
    let (m_notes, m_plan) = (child(&cut_dir, "notes.txt"), child(&cut_dir, "plan.txt"));
    let asked_move = until_answering(&mut m, "the move", cancel, |r| r.idle() && exists(&m_notes) && !exists(&notes));
    let moved = read(&m_notes) == before_notes && read(&m_plan) == before_plan && !exists(&plan);
    m.until("the clipboard emptied", |_| !clipboard_has_files());
    m.until("the move's undo record", |r| r.shared.undo.borrow().len() == 1);
    m.h.key("Ctrl+Z");
    let back_asked = until_answering(&mut m, "the move back", cancel, |r| r.idle() && exists(&notes));
    let back = read(&notes) == before_notes && read(&plan) == before_plan && !exists(&m_notes);
    m.shared.services.ops.shutdown();
    a.shared.services.ops.shutdown();
    let row = json!({
        "copied": copied, "copy_asked": asked_copy, "undo_copy_gone": copies_gone, "undo_copy_asked": undo_asked,
        "moved": moved, "move_asked": asked_move, "clipboard_emptied": true, "moved_back": back,
        "move_back_asked": back_asked, "bin_off": bin_off, "undo_copy_kept": copies_kept, "undo_named": undo_named,
    });
    assert!(copied && moved && back, "{volume}: {row}");
    if bin_off {
        eprintln!(
            "{volume}: the copies' recycle is not applicable: this user turned this volume's Recycle Bin off, so the \
             host keeps the copies and the undo says so"
        );
        assert!(
            !copies_gone && copies_kept && undo_named,
            "{volume}: with its Recycle Bin off the copies' undo keeps both copies and names them: {row}"
        );
    } else {
        assert!(copies_gone || undo_asked, "{volume}: the copies' undo neither recycled them nor asked: {row}");
    }
    row
}

#[test]
#[ignore = "disposable: CI files-disposable job only"]
fn disposable_paste_between_the_volumes() {
    common::disposable();
    let _turn = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    ole();
    let data = TempRoot::new("disp_paste");
    let vols: Vec<String> = VARS.into_iter().map(var).collect();
    let fence = fence(&data, &vols);
    let owner = owner();
    let mut failed = Vec::new();
    if !gate::PASTE_LIVE {
        let src = seed(&data, &vols[0], &[("notes.txt", b"made-up notes")]);
        let path = record("switch", switch_off(&data, &src, &fence, owner));
        println!("paste record: {}", path.display());
        return;
    }
    for (from, to) in LEGS {
        let key = format!("{from}->{to}");
        let row = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let src = seed(&data, &var(from), &[("notes.txt", b"made-up notes"), ("plan.txt", b"made-up plan")]);
            to_volume(&data, &src, &var(to), &fence, owner)
        }));
        let row = match row {
            Ok(row) => row,
            Err(e) => {
                let why =
                    e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
                failed.push(key.clone());
                json!({"failed": why})
            }
        };
        println!("paste {key}: {row}");
        let path = record(&key, row);
        println!("paste record: {}", path.display());
    }
    assert!(failed.is_empty(), "failed on {failed:?}: see disposable/paste.json");
}

#[test]
#[ignore = "disposable: CI files-disposable job only"]
fn disposable_paste_conflict_dialog() {
    common::disposable();
    let _turn = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    ole();
    let data = TempRoot::new("disp_paste_conflict");
    let vols: Vec<String> = VARS.into_iter().map(var).collect();
    let fence = fence(&data, &vols);
    let owner = owner();
    let src = seed(&data, &vols[0], &[("notes.txt", b"newer notes")]);
    let dst = seed(&data, &vols[1], &[("notes.txt", b"older notes")]);
    let target = child(&dst, "notes.txt");
    if !gate::PASTE_LIVE {
        record("conflict", switch_off(&data, &src, &fence, owner));
        return;
    }
    let mut a = open(&data, &src, &["notes.txt"], &fence, owner);
    a.h.key("Ctrl+A").key("Ctrl+C");
    let mut b = open(&data, &dst, &["notes.txt"], &fence, owner);
    // Cancelled: the destination is unchanged.
    b.h.key("Ctrl+V");
    let ran = |r: &Run| r.idle() && !r.shared.ops.borrow().rows().is_empty();
    let asked = until_answering(&mut b, "the cancelled paste", cancel, ran);
    let kept = read(&target) == b"older notes";
    // Replace: the source's bytes.
    b.h.key("Ctrl+V");
    let newer = |r: &Run| r.idle() && read(&target) == b"newer notes";
    let replace_asked = until_answering(&mut b, "the replacing paste", replace, newer);
    let replaced = read(&target) == b"newer notes";
    let dump = b.h.a11y_dump();
    b.shared.services.ops.shutdown();
    a.shared.services.ops.shutdown();
    let row = json!({"cancel_asked": asked, "cancel_kept": kept, "replace_asked": replace_asked, "replaced": replaced});
    let path = record("conflict", row.clone());
    println!("paste conflict: {row} in {}", path.display());
    assert!(asked && kept, "Windows' dialog was cancelled and nothing changed: {row}\n{dump}");
    assert!(replace_asked && replaced, "Replace took the source's bytes: {row}\n{dump}");
}

#[test]
#[ignore = "disposable: CI files-disposable job only"]
fn disposable_paste_of_files_placed_as_file_explorer_does() {
    common::disposable();
    let _turn = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    ole();
    let data = TempRoot::new("disp_paste_explorer");
    let vols: Vec<String> = VARS.into_iter().map(var).collect();
    let fence = fence(&data, &vols);
    let owner = owner();
    let src = seed(&data, &vols[0], &[("notes.txt", b"made-up notes"), ("plan.txt", b"made-up plan")]);
    let (copy_dir, cut_dir) = (seed(&data, &vols[1], &[]), seed(&data, &vols[1], &[]));
    let path = |d: &WidePath, n: &str| PathBuf::from(child(d, n).to_string_lossy());
    if !gate::PASTE_LIVE {
        record("file_explorer", switch_off(&data, &src, &fence, owner));
        return;
    }
    place_as_file_explorer(&[path(&src, "notes.txt"), path(&src, "plan.txt")], false);
    let mut b = open(&data, &copy_dir, &[], &fence, owner);
    let paste = oled_ui::CommandId(files_engine::keys::Cmd::Paste as u32);
    let paste_on = b.h.screen().toolbar().bar().item(paste).is_some_and(|i| i.enabled);
    b.h.key("Ctrl+V");
    let (c_notes, c_plan) = (child(&copy_dir, "notes.txt"), child(&copy_dir, "plan.txt"));
    until_answering(&mut b, "the copy", cancel, |r| r.idle() && exists(&c_notes) && exists(&c_plan));
    let copied = read(&c_notes) == b"made-up notes" && read(&c_plan) == b"made-up plan";
    let kept = exists(&child(&src, "notes.txt"));
    b.shared.services.ops.shutdown();
    place_as_file_explorer(&[path(&src, "plan.txt")], true);
    let mut m = open(&data, &cut_dir, &[], &fence, owner);
    m.h.key("Ctrl+V");
    let moved_to = child(&cut_dir, "plan.txt");
    until_answering(&mut m, "the move", cancel, |r| r.idle() && exists(&moved_to));
    let moved = read(&moved_to) == b"made-up plan" && !exists(&child(&src, "plan.txt"));
    m.until("the clipboard emptied", |_| !clipboard_has_files());
    m.shared.services.ops.shutdown();
    let row = json!({"paste_enabled": paste_on, "copied": copied, "sources_kept": kept, "moved": moved});
    let at = record("file_explorer", row.clone());
    println!("paste as File Explorer: {row} in {}", at.display());
    assert!(paste_on && copied && kept && moved, "{row}");
}
