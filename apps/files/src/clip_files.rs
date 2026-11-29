//! Cut, Copy and Paste of files through the clipboard. Copy and Cut put the selection on the kit's
//! clipboard as files (CF_HDROP and its drop effect, as File Explorer puts them) from the UI thread; Paste reads the
//! file list any program put there and asks the operations host for a copy or a move into the open folder (or the
//! folder a menu's Paste was invoked on), through ops_ui::request and its gate, with Windows' own dialog on a name
//! clash. The window looks at the clipboard only when it activates, when an input arrives (before the command bar lays
//! out, and so before any menu opens) and on Paste itself: the kit has no listener and nothing polls. The cut belongs
//! to the process: its items draw at half alpha until they are pasted, the clipboard's sequence number moves on, or
//! Esc. Once a paste of cut items has finished, the clipboard is emptied as File Explorer does; nothing ever asks the
//! program that put the items there to delete them. The checks and the paths' forms are pure functions; the bytes of
//! the format itself are the kit's (host/clipboard.rs), which writes and reads it.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::rc::Rc;

use oled_trust::frame::files::Location;
use oled_ui::{DropEffect, EventCx, Reply};

use crate::keys::Cmd;
use crate::listing::WidePath;
use crate::ops::checks::{folded, within};
use crate::ops_ui::{self, name_of, MutReq};
use crate::status::{self, Notice, NoticeAct};
use crate::toolmenus::Why;
use crate::tr::{k, t, tf};
use crate::window::{self, FilesScreen};

// ---- the pure part ----------------------------------------------------------------------------------------------

/// The names of cut items by their folder: what a listing's rows look up to draw at half alpha.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CutNames {
    by_dir: HashMap<WidePath, HashSet<Box<[u8]>>>,
}

impl CutNames {
    pub fn of(items: &[WidePath]) -> CutNames {
        let mut by_dir: HashMap<WidePath, HashSet<Box<[u8]>>> = HashMap::new();
        for p in items {
            let (Some(dir), Some(name)) = (p.parent(), p.file_name()) else { continue };
            let mut wtf8 = Vec::new();
            crate::listing::collate::utf16_to_wtf8(name, &mut wtf8);
            by_dir.entry(dir).or_default().insert(wtf8.into_boxed_slice());
        }
        CutNames { by_dir }
    }

    /// The entry `name` (WTF-8, as a listing holds it) of the folder `dir` is cut.
    pub fn has(&self, dir: &WidePath, name: &[u8]) -> bool {
        self.by_dir.get(dir).is_some_and(|names| names.contains(name))
    }
}

/// What this process put on the clipboard as cut, with the clipboard's sequence number right after it did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cut {
    pub items: Vec<WidePath>,
    pub seq: u32,
}

/// The process's cut, shared by its windows (Shared.clip). The serial moves on with every change, so that each window
/// knows when its tables must look again.
#[derive(Debug, Default)]
pub struct ClipState {
    cut: Option<Cut>,
    names: Option<Rc<CutNames>>,
    serial: u64,
}

impl ClipState {
    pub fn cut(&self) -> Option<&Cut> {
        self.cut.as_ref()
    }

    pub fn names(&self) -> Option<Rc<CutNames>> {
        self.names.clone()
    }

    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// A new cut, or none: every window's rows follow.
    pub fn set_cut(&mut self, cut: Option<Cut>) {
        self.names = cut.as_ref().map(|c| Rc::new(CutNames::of(&c.items)));
        self.cut = cut;
        self.serial += 1;
    }
}

/// What one window knows of the clipboard since it last looked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// The clipboard held files: Paste may run.
    pub has_files: bool,
    /// The ClipState serial this window's tables draw.
    pub serial: u64,
}

/// Why a paste is refused before anything reaches the operations host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// A path that is not an absolute file-system path (a device, a relative path, a name too long).
    BadPath,
    /// The item is on the clipboard twice.
    Twice(String),
    /// The destination is the item or lies inside it: a folder into itself.
    IntoItself(String),
    /// An item of a Recycle Bin: there it carries the bin's own name ($R...), and only File Explorer restores it under
    /// its original one.
    InBin,
}

/// What a paste does once it passed the checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    Copy(Vec<WidePath>),
    Move(Vec<WidePath>),
    /// Nothing to paste, or a move of items that are all in the destination already.
    Nothing,
}

/// The items of a copy that are in the destination already, apart from the others: each part is its own copy, so that
/// the shell names the copies of the first and Windows' own dialog still asks about a clash of the second. Pure.
pub fn split_own(items: Vec<WidePath>, dest: &WidePath) -> (Vec<WidePath>, Vec<WidePath>) {
    let key = folded(dest.units());
    items.into_iter().partition(|p| p.parent().is_some_and(|d| folded(d.units()) == key))
}

/// The items as the clipboard holds them.
pub fn to_clip(items: &[WidePath]) -> Vec<PathBuf> {
    items.iter().map(|p| PathBuf::from(OsString::from_wide(p.units()))).collect()
}

/// The clipboard's paths as the engine takes them; one path that is not an absolute file-system path refuses them all,
/// and so does one in a Recycle Bin (in_bin).
pub fn from_clip(paths: &[PathBuf]) -> Result<Vec<WidePath>, Refused> {
    paths
        .iter()
        .map(|p| match WidePath::new(&p.as_os_str().encode_wide().collect::<Vec<u16>>()) {
            Ok(w) if in_bin(&w) => Err(Refused::InBin),
            Ok(w) => Ok(w),
            Err(_) => Err(Refused::BadPath),
        })
        .collect()
}

/// `p` is a Recycle Bin's folder or lies in one: a component, its trailing dots and spaces dropped as Win32 drops them,
/// is $Recycle.Bin (compared as Windows compares names), at a volume's root or at a volume mounted in a folder. The
/// bin's items carry its own names there ($R...): a paste would move or copy them under those names. Pure.
fn in_bin(p: &WidePath) -> bool {
    let bin = folded(&"$Recycle.Bin".encode_utf16().collect::<Vec<u16>>());
    p.units().split(|&c| c == u16::from(b'\\')).any(|c| {
        let end = c.iter().rposition(|&u| u != u16::from(b'.') && u != u16::from(b' ')).map_or(0, |i| i + 1);
        folded(c.get(..end).unwrap_or_default()) == bin
    })
}

/// A paste of `items` into `dest` with the clipboard's drop effect. Refused when an item is there twice (compared as
/// Windows compares names) or when the destination is an item or lies inside one; a move leaves out the items already
/// in `dest` (a cut pasted into its own folder changes nothing). A copy into the items' own folder is a copy: the
/// shell names it as File Explorer does.
pub fn plan(items: Vec<WidePath>, dest: &WidePath, effect: DropEffect) -> Result<Plan, Refused> {
    let mut seen = HashSet::with_capacity(items.len());
    for p in &items {
        if !seen.insert(folded(p.units())) {
            return Err(Refused::Twice(name_of(p)));
        }
        if within(dest, p) {
            return Err(Refused::IntoItself(name_of(p)));
        }
    }
    let dest_key = folded(dest.units());
    let items = match effect {
        DropEffect::Copy => items,
        DropEffect::Move => {
            items.into_iter().filter(|p| p.parent().is_none_or(|d| folded(d.units()) != dest_key)).collect()
        }
    };
    Ok(match (items.is_empty(), effect) {
        (true, _) => Plan::Nothing,
        (false, DropEffect::Copy) => Plan::Copy(items),
        (false, DropEffect::Move) => Plan::Move(items),
    })
}

// ---- the window ---------------------------------------------------------------------------------------------------

fn live(s: &FilesScreen) -> bool {
    s.shared.paste_live.get()
}

/// The open folder, when the active tab lists one.
fn open_folder(s: &FilesScreen) -> Option<WidePath> {
    match s.tabs.active().nav.location() {
        Location::Fs(p) => Some(p.clone()),
        _ => None,
    }
}

/// Looks at the clipboard: whether it holds files (Paste's state), and whether the process's cut is still what it
/// holds (a new sequence number ends the cut). True when what the window shows changed. Nothing is read while the
/// clipboard commands wait for their switch.
pub fn look(s: &mut FilesScreen, cx: &mut EventCx) -> bool {
    if !live(s) {
        return false;
    }
    let (has, seq) = {
        let c = cx.clipboard();
        (c.has_files(), c.sequence())
    };
    let mut changed = std::mem::replace(&mut s.clip.has_files, has) != has;
    if s.shared.clip.borrow().cut().is_some_and(|c| c.seq != seq) {
        end_cut(s);
        changed = true;
    }
    changed
}

/// The process's cut ends: every window's rows draw as before.
fn end_cut(s: &mut FilesScreen) {
    s.shared.clip.borrow_mut().set_cut(None);
    window::bump_all(&s.shared);
}

/// This window's tables follow the process's cut (from settle, after every event and message). True when they had to.
pub fn sync(s: &mut FilesScreen) -> bool {
    let (serial, names) = {
        let c = s.shared.clip.borrow();
        (c.serial(), c.names())
    };
    if s.clip.serial == serial {
        return false;
    }
    s.clip.serial = serial;
    for t in s.tabs.iter_mut() {
        t.table.model_mut().set_cut_names(names.clone());
    }
    true
}

/// Cut, Copy and Paste: their keys, their buttons and the More menu's rows.
pub fn cmd(s: &mut FilesScreen, cx: &mut EventCx, c: Cmd) -> Reply {
    match c {
        Cmd::Cut | Cmd::Copy => {
            let items = crate::menu::selected(s);
            put_checked(s, cx, items, c == Cmd::Cut)
        }
        Cmd::Paste => paste(s, cx, None),
        _ => Reply::None,
    }
}

/// Copy or Cut of `items` of the open folder, under the switch and the gate's answer for the folder: while either
/// says no, the not-available notice and nothing on the clipboard.
pub fn put_checked(s: &mut FilesScreen, cx: &mut EventCx, items: Vec<WidePath>, cut: bool) -> Reply {
    if !live(s) {
        crate::menu::not_in_beta(s, cx);
        return Reply::Redraw;
    }
    // Home and the other pages list no folder: nothing to put.
    let Some(dir) = open_folder(s) else { return Reply::None };
    if !s.toolbar.may_change(&dir) {
        crate::menu::not_in_beta(s, cx);
        return Reply::Redraw;
    }
    put(s, cx, items, cut)
}

/// The items on the clipboard as files, to copy or (`cut`) to move; a cut draws them at half alpha. A clipboard
/// another program holds: the notice, and the cut stays as it was.
fn put(s: &mut FilesScreen, cx: &mut EventCx, items: Vec<WidePath>, cut: bool) -> Reply {
    if items.is_empty() {
        return Reply::None;
    }
    let effect = if cut { DropEffect::Move } else { DropEffect::Copy };
    if !cx.clipboard().set_files(&to_clip(&items), effect) {
        status::notice(s, cx, Notice::new(t(k::FILES_CLIP_BUSY, cx.lang())));
        return Reply::Relayout;
    }
    let seq = cx.clipboard().sequence();
    s.clip.has_files = true;
    // What the clipboard held is gone: an earlier cut ends, a new one begins.
    if cut || s.shared.clip.borrow().cut().is_some() {
        s.shared.clip.borrow_mut().set_cut(cut.then_some(Cut { items, seq }));
        window::bump_all(&s.shared);
    }
    Reply::Relayout
}

/// Paste into `into` (the folder a menu's Paste was invoked on) or the open folder: the clipboard's files, checked,
/// then a copy or a move through ops_ui::request. A move carries the clipboard's sequence number, so that its end
/// empties the clipboard when it still holds them (paste_done); the same move asked again while it runs is dropped.
pub fn paste(s: &mut FilesScreen, cx: &mut EventCx, into: Option<WidePath>) -> Reply {
    if !live(s) {
        crate::menu::not_in_beta(s, cx);
        return Reply::Redraw;
    }
    look(s, cx);
    if into.as_ref().is_some_and(|d| !folder_here(s, d)) {
        return Reply::None;
    }
    let Some(dest) = into.or_else(|| open_folder(s)) else { return Reply::None };
    if !s.toolbar.may_change(&dest) {
        crate::menu::not_in_beta(s, cx);
        return Reply::Redraw;
    }
    let Some(clip) = cx.clipboard().files() else {
        s.clip.has_files = false;
        return Reply::Relayout;
    };
    let seq = cx.clipboard().sequence();
    let planned = from_clip(&clip.paths).and_then(|items| plan(items, &dest, clip.effect));
    match planned {
        Err(why) => refused(s, cx, &why),
        Ok(Plan::Nothing) => Reply::None,
        Ok(Plan::Copy(items)) => {
            let (own, others) = split_own(items, &dest);
            for items in [others, own].into_iter().filter(|part| !part.is_empty()) {
                ops_ui::request(s, cx, MutReq::Copy { items, dest: dest.clone() });
            }
            Reply::Relayout
        }
        Ok(Plan::Move(items)) => {
            if s.shared.ops.borrow().moving(seq) {
                return Reply::None;
            }
            ops_ui::request(s, cx, MutReq::Move { items, dest, clip: Some(seq) });
            Reply::Relayout
        }
    }
}

/// `p` is the folder the active tab lists or a folder listed in it: where a menu's Paste may go.
fn folder_here(s: &FilesScreen, p: &WidePath) -> bool {
    let l = s.tabs.active().table.model().listing();
    if p == l.dir() {
        return true;
    }
    let (Some(parent), Some(name)) = (p.parent(), p.file_name()) else { return false };
    if &parent != l.dir() {
        return false;
    }
    let mut wtf8 = Vec::new();
    crate::listing::collate::utf16_to_wtf8(name, &mut wtf8);
    l.find(&wtf8).is_some_and(|id| l.is_dir(id))
}

/// A refused paste: why, in the status line (File Explorer offered for paths this window does not take).
fn refused(s: &mut FilesScreen, cx: &mut EventCx, why: &Refused) -> Reply {
    let lang = cx.lang();
    let notice = match why {
        Refused::BadPath | Refused::InBin => Notice {
            action: Some((t(k::FILES_ACTION_OPEN_EXPLORER_ARROW, lang), NoticeAct::OpenInExplorer)),
            ..Notice::new(t(k::FILES_CLIP_BAD, lang))
        },
        Refused::Twice(name) => Notice::new(tf(k::FILES_CLIP_TWICE, lang, &[("name", name)])),
        Refused::IntoItself(name) => Notice::new(tf(k::FILES_CLIP_INTO_ITSELF, lang, &[("name", name)])),
    };
    status::notice(s, cx, notice);
    Reply::Relayout
}

/// Esc while a cut waits: the cut ends and, when the clipboard still holds it, the clipboard is emptied, so that a
/// later Paste cannot move what no longer looks cut. True when there was a cut.
pub fn escape(s: &mut FilesScreen, cx: &mut EventCx) -> bool {
    let Some(seq) = s.shared.clip.borrow().cut().map(|c| c.seq) else { return false };
    cx.clipboard().clear_if(seq);
    s.clip.has_files = cx.clipboard().has_files();
    end_cut(s);
    true
}

/// A move of the clipboard's files finished: the clipboard is emptied when it still holds them (as File Explorer does
/// after a paste of cut items), and the process's cut of them ends.
pub fn paste_done(s: &mut FilesScreen, cx: &mut EventCx, seq: u32) {
    cx.clipboard().clear_if(seq);
    if s.shared.clip.borrow().cut().is_some_and(|c| c.seq == seq) {
        end_cut(s);
    }
    s.clip.has_files = cx.clipboard().has_files();
}

/// Paste's reason while it cannot run, for the command bar (toolmenus::avail).
pub fn paste_why(s: &FilesScreen) -> Option<Why> {
    (!s.clip.has_files).then_some(Why::ClipboardEmpty)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> WidePath {
        WidePath::parse(s).unwrap()
    }

    #[test]
    fn a_folder_never_goes_into_itself() {
        let dir = p(r"C:\made-up\projects");
        for dest in [r"C:\made-up\projects", r"C:\made-up\projects\2026", r"c:\MADE-UP\Projects\2026\q4"] {
            for effect in [DropEffect::Copy, DropEffect::Move] {
                assert_eq!(
                    plan(vec![dir.clone()], &p(dest), effect),
                    Err(Refused::IntoItself("projects".into())),
                    "{dest} {effect:?}"
                );
            }
        }
        let sibling = p(r"C:\made-up\projects-old");
        assert_eq!(plan(vec![dir.clone()], &sibling, DropEffect::Move), Ok(Plan::Move(vec![dir.clone()])));
        let root = p(r"D:\");
        assert_eq!(plan(vec![root], &p(r"D:\backup"), DropEffect::Copy), Err(Refused::IntoItself("D:\\".into())));
    }

    #[test]
    fn the_same_item_twice_is_refused() {
        let a = p(r"C:\made-up\notes.txt");
        let again = p(r"C:\MADE-UP\Notes.TXT");
        let dest = p(r"C:\made-up\elsewhere");
        assert_eq!(plan(vec![a.clone(), again], &dest, DropEffect::Copy), Err(Refused::Twice("Notes.TXT".into())));
        assert_eq!(plan(vec![a.clone()], &dest, DropEffect::Copy), Ok(Plan::Copy(vec![a])));
    }

    #[test]
    fn a_move_into_its_own_folder_changes_nothing_and_a_copy_is_a_copy() {
        let dir = p(r"C:\made-up\documents");
        let a = p(r"C:\made-up\documents\notes.txt");
        let b = p(r"C:\made-up\other\plan.pdf");
        assert_eq!(plan(vec![a.clone()], &dir, DropEffect::Move), Ok(Plan::Nothing));
        assert_eq!(plan(vec![a.clone()], &p(r"c:\made-up\DOCUMENTS"), DropEffect::Move), Ok(Plan::Nothing));
        assert_eq!(plan(vec![a.clone(), b.clone()], &dir, DropEffect::Move), Ok(Plan::Move(vec![b])), "the others go");
        assert_eq!(plan(vec![a.clone()], &dir, DropEffect::Copy), Ok(Plan::Copy(vec![a])), "the shell names the copy");
        assert_eq!(plan(Vec::new(), &dir, DropEffect::Copy), Ok(Plan::Nothing));
    }

    #[test]
    fn a_copy_keeps_the_items_already_in_the_destination_apart() {
        let dir = p(r"C:\made-up\documents");
        let a = p(r"C:\made-up\documents\notes.txt");
        let b = p(r"C:\made-up\documents\2026\plan.pdf");
        let c = p(r"C:\MADE-UP\Documents\photo.png");
        assert_eq!(split_own(vec![a.clone(), b.clone(), c.clone()], &dir), (vec![a, c], vec![b]));
        assert_eq!(split_own(Vec::new(), &dir), (Vec::new(), Vec::new()));
    }

    #[test]
    fn clipboard_paths_round_trip_and_odd_ones_are_refused() {
        let items = vec![p("C:\\made-up\\f\u{f6}lder\\a.txt"), p(r"\\server\share\b.txt")];
        let clip = to_clip(&items);
        assert_eq!(clip[0], PathBuf::from("C:\\made-up\\f\u{f6}lder\\a.txt"));
        assert_eq!(from_clip(&clip), Ok(items));
        // A lone surrogate survives the round trip (NTFS allows it in a name).
        let lone = WidePath::new(&[u16::from(b'C'), u16::from(b':'), u16::from(b'\\'), 0xD800]).unwrap();
        assert_eq!(from_clip(&to_clip(std::slice::from_ref(&lone))), Ok(vec![lone]));
        for bad in [r"notes.txt", r"\\.\PhysicalDrive0", r"C:notes.txt", r"\\?\GLOBALROOT\x"] {
            assert_eq!(from_clip(&[PathBuf::from(bad)]), Err(Refused::BadPath), "{bad}");
        }
    }

    #[test]
    fn items_of_a_recycle_bin_are_never_pasted() {
        let dest = p(r"C:\made-up\b");
        for bin in [
            r"C:\$Recycle.Bin\S-1-5-21-1000-2000-3000-1001\$RAB12CD.docx",
            r"D:\$RECYCLE.BIN\S-1-5-21-9\$RX1\inner.txt",
            r"C:\$Recycle.Bin",
            r"C:\$Recycle.Bin. \S-1-5-18\desktop.ini",
            r"C:\made-up\mount\$recycle.bin\S-1-5-18\$R1.txt",
            r"\\server\share\$Recycle.Bin\S-1-5-21\$R1.txt",
            r"\\?\E:\$Recycle.Bin\S-1-5-21\$R2.txt",
            "E:/$Recycle.Bin/S-1-5-21/$R3.txt",
        ] {
            let clip = [PathBuf::from(r"C:\made-up\a.txt"), PathBuf::from(bin)];
            for effect in [DropEffect::Copy, DropEffect::Move] {
                let planned = from_clip(&clip).and_then(|items| plan(items, &dest, effect));
                assert_eq!(planned, Err(Refused::InBin), "{bin} {effect:?}");
            }
        }
        let ok = [r"C:\made-up\$Recycle.Bin.old\a.txt", r"C:\made-up\Recycle.Bin\a.txt", r"C:\made-up\$RAB12CD.docx"];
        for fine in ok {
            assert!(from_clip(&[PathBuf::from(fine)]).is_ok(), "{fine}");
        }
    }

    #[test]
    fn cut_names_find_rows_by_folder_and_name() {
        let names = CutNames::of(&[p(r"C:\made-up\a\notes.txt"), p(r"C:\made-up\b\plan.pdf")]);
        assert!(names.has(&p(r"C:\made-up\a"), b"notes.txt"));
        assert!(!names.has(&p(r"C:\made-up\b"), b"notes.txt"), "another folder");
        assert!(names.has(&p(r"C:\made-up\b"), b"plan.pdf"));
        let mut st = ClipState::default();
        assert_eq!((st.serial(), st.names()), (0, None));
        st.set_cut(Some(Cut { items: vec![p(r"C:\made-up\a\notes.txt")], seq: 7 }));
        assert_eq!(st.serial(), 1);
        assert!(st.names().is_some_and(|n| n.has(&p(r"C:\made-up\a"), b"notes.txt")));
        st.set_cut(None);
        assert_eq!((st.serial(), st.names(), st.cut()), (2, None, None));
    }
}
