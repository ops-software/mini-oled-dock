//! The places the operations host never changes, whatever the build switches say, and what it asks the disk of an
//! item before IFileOperation exists.
//!
//! - Sealed: the Windows folder, the program folders and the shared program data. Nothing at or below them changes,
//!   as an item or as a destination, by any kind of operation.
//! - At the root of every volume or share, the names Windows keeps there for itself (every name that starts with '$',
//!   System Volume Information, Recovery, Config.Msi and the like): sealed too, except that an item inside a
//!   $Recycle.Bin folder may be moved out of it (an undo restores a recycled item that way).
//! - Kept: the Users folder, every profile in it, this user's profile, its known folders and the temporary folder.
//!   What lies inside them may change; they themselves, and any item that holds one of them or a sealed place, are
//!   never deleted, renamed or moved.
//!
//! Places::check is pure over the text of a path (each component's trailing dots and spaces dropped, as Win32 drops
//! them). The runner also checks the real path of each top-level item and of the folder that gains something, read
//! through a handle (look: 8.3 aliases, substituted drives and links on the way resolved), whether it is the root of a
//! volume (a mount folder included), and whether the user's own rights allow the access the operation needs: when
//! Windows refuses it, the operation is refused (Refusal::Elevated) before IFileOperation could offer an elevation
//! prompt. An item is judged as itself (a link in its last component is the link); the folder that gains something
//! is judged through a link in its last component (a junction, a directory symbolic link, a mount folder), since
//! IFileOperation writes into the link's target. The probe opens a handle and closes it unused; it never changes the
//! item. After a copy or a move, the sink asks the same way which item a path names (item_key), to tell an item put
//! beside an older one from one that took its place.

use std::sync::{Arc, OnceLock};

use oled_trust::frame::files::{OpKind, Refusal, WidePath};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetFileInformationByHandle, GetFinalPathNameByHandleW, GetVolumePathNameW, BY_HANDLE_FILE_INFORMATION,
    DELETE, FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, GETFINALPATHNAMEBYHANDLE_FLAGS, OPEN_EXISTING, VOLUME_NAME_DOS,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Favorites, FOLDERID_LocalAppData,
    FOLDERID_LocalAppDataLow, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Profile, FOLDERID_ProgramData,
    FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_Programs, FOLDERID_Public, FOLDERID_PublicDesktop,
    FOLDERID_PublicDocuments, FOLDERID_PublicDownloads, FOLDERID_PublicMusic, FOLDERID_PublicPictures,
    FOLDERID_PublicVideos, FOLDERID_RoamingAppData, FOLDERID_SkyDrive, FOLDERID_StartMenu, FOLDERID_Startup,
    FOLDERID_UserProfiles, FOLDERID_Videos, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
};

use super::checks::{same_path, within};

const BS: u16 = b'\\' as u16;

/// The names Windows keeps at the root of a volume for itself, besides every name that starts with '$'.
const ROOT_SYSTEM: [&str; 10] = [
    "System Volume Information",
    "Recovery",
    "Config.Msi",
    "Boot",
    "bootmgr",
    "BOOTNXT",
    "pagefile.sys",
    "hiberfil.sys",
    "swapfile.sys",
    "Documents and Settings",
];

/// The bin's folder at a volume's root: what lies inside it may only be moved out (a restore).
const BIN: &str = "$Recycle.Bin";

/// The places of this machine the host never changes (see the module comment).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Places {
    /// Nothing at or below these changes.
    pub sealed: Vec<WidePath>,
    /// These folders themselves are never deleted, renamed or moved, nor is anything that holds one.
    pub kept: Vec<WidePath>,
    /// Folders whose every direct child is kept too (the Users folder: every profile).
    pub kept_parents: Vec<WidePath>,
}

/// The kinds that take an item away from where it is.
pub fn removes(kind: OpKind) -> bool {
    matches!(kind, OpKind::Recycle | OpKind::DeletePermanent | OpKind::Move | OpKind::Rename)
}

fn same_name(a: &[u16], b: &str) -> bool {
    let b: Vec<u16> = b.encode_utf16().collect();
    same_path_units(a, &b)
}

fn same_path_units(a: &[u16], b: &[u16]) -> bool {
    a.len() == b.len() && super::checks::folded(a) == super::checks::folded(b)
}

/// Each component without its trailing dots and spaces, as Win32 resolves a path that is not in its \\?\ form (the
/// shell is given that form below MAX_PATH): "C:\Windows. \x" names C:\Windows\x. None when nothing is trimmed.
fn trimmed(p: &WidePath) -> Option<WidePath> {
    let u = p.units();
    let dirty = u.split(|&c| c == BS).any(|c| c.last().is_some_and(|&l| l == u16::from(b'.') || l == u16::from(b' ')));
    if !dirty {
        return None;
    }
    let mut out: Vec<u16> = Vec::with_capacity(u.len());
    for (i, c) in u.split(|&c| c == BS).enumerate() {
        if i > 0 {
            out.push(BS);
        }
        let mut end = c.len();
        while end > 0 && matches!(c.get(end - 1), Some(&l) if l == u16::from(b'.') || l == u16::from(b' ')) {
            end -= 1;
        }
        out.extend_from_slice(c.get(..end).unwrap_or_default());
    }
    WidePath::new(&out).ok()
}

/// The units of the volume's or share's root ("X:\" or "\\srv\share"), then the rest after its separator.
fn split_root(u: &[u16]) -> (usize, &[u16]) {
    if u.starts_with(&[BS, BS]) {
        let mut seps = u.iter().enumerate().skip(2).filter(|(_, &c)| c == BS).map(|(i, _)| i);
        let _server_end = seps.next();
        match seps.next() {
            Some(share_end) => (share_end, u.get(share_end + 1..).unwrap_or_default()),
            None => (u.len(), &[]),
        }
    } else {
        (3.min(u.len()), u.get(3..).unwrap_or_default())
    }
}

impl Places {
    /// Ok when an operation of `kind` may act on `p`: an item of the operation, or its destination (checked as Copy,
    /// or as NewFolder for the folder a new item appears in). Root when `p` is a place this host never changes.
    pub fn check(&self, p: &WidePath, kind: OpKind) -> Result<(), Refusal> {
        match trimmed(p) {
            Some(t) => self.check_text(&t, kind).and_then(|()| self.check_text(p, kind)),
            None => self.check_text(p, kind),
        }
    }

    fn check_text(&self, p: &WidePath, kind: OpKind) -> Result<(), Refusal> {
        let (_, rest) = split_root(p.units());
        let mut comps = rest.split(|&c| c == BS).filter(|c| !c.is_empty());
        if let Some(first) = comps.next() {
            let system = first.first() == Some(&u16::from(b'$')) || ROOT_SYSTEM.iter().any(|n| same_name(first, n));
            let restore = kind == OpKind::Move && same_name(first, BIN) && comps.next().is_some();
            if system && !restore {
                return Err(Refusal::Root);
            }
        }
        if self.sealed.iter().any(|s| within(p, s)) {
            return Err(Refusal::Root);
        }
        if removes(kind) {
            let holds = self.sealed.iter().chain(&self.kept).any(|s| within(s, p));
            let profile = p.parent().is_some_and(|q| self.kept_parents.iter().any(|k| same_path(&q, k)));
            if holds || profile {
                return Err(Refusal::Root);
            }
        }
        Ok(())
    }
}

/// This machine's places, read once per process (the Windows folder, the known folders, the temporary folder).
pub fn system() -> Arc<Places> {
    static PLACES: OnceLock<Arc<Places>> = OnceLock::new();
    PLACES.get_or_init(|| Arc::new(read_system())).clone()
}

fn known(id: &windows::core::GUID) -> Option<WidePath> {
    // SAFETY: a known folder id and default flags; the returned string is freed below.
    let p: PWSTR = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok()?;
    // SAFETY: `p` is the NUL-terminated string returned by the call above, read once.
    let units: Vec<u16> = unsafe { p.as_wide() }.to_vec();
    // SAFETY: allocated with CoTaskMemAlloc by SHGetKnownFolderPath; not used afterwards.
    unsafe { CoTaskMemFree(Some(p.0 as *const std::ffi::c_void)) };
    WidePath::new(&units).ok()
}

/// Each path, and its long form when it differs (a path given with 8.3 aliases).
fn with_long(list: Vec<WidePath>) -> Vec<WidePath> {
    let mut out = Vec::with_capacity(list.len() * 2);
    for p in list {
        if let Some(l) = super::sink::long_form(&p) {
            out.push(l);
        }
        out.push(p);
    }
    out
}

fn read_system() -> Places {
    let mut sealed = Vec::new();
    let mut buf = [0u16; 260];
    // SAFETY: a writable buffer whose length the call reads from the slice.
    let n = unsafe { GetSystemWindowsDirectoryW(Some(&mut buf)) } as usize;
    if let Some(w) = buf.get(..n).and_then(|u| WidePath::new(u).ok()) {
        sealed.push(w);
    }
    sealed.extend(
        [&FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX86, &FOLDERID_ProgramData].into_iter().filter_map(known),
    );
    let kept_ids = [
        &FOLDERID_UserProfiles,
        &FOLDERID_Profile,
        &FOLDERID_Public,
        &FOLDERID_PublicDesktop,
        &FOLDERID_PublicDocuments,
        &FOLDERID_PublicDownloads,
        &FOLDERID_PublicMusic,
        &FOLDERID_PublicPictures,
        &FOLDERID_PublicVideos,
        &FOLDERID_Desktop,
        &FOLDERID_Documents,
        &FOLDERID_Downloads,
        &FOLDERID_Pictures,
        &FOLDERID_Music,
        &FOLDERID_Videos,
        &FOLDERID_Favorites,
        &FOLDERID_SkyDrive,
        &FOLDERID_RoamingAppData,
        &FOLDERID_LocalAppData,
        &FOLDERID_LocalAppDataLow,
        &FOLDERID_StartMenu,
        &FOLDERID_Programs,
        &FOLDERID_Startup,
    ];
    let mut kept: Vec<WidePath> = kept_ids.into_iter().filter_map(known).collect();
    if let Ok(t) = WidePath::parse(&std::env::temp_dir().to_string_lossy()) {
        kept.push(t);
    }
    let kept_parents: Vec<WidePath> = known(&FOLDERID_UserProfiles).into_iter().collect();
    Places { sealed: with_long(sealed), kept: with_long(kept), kept_parents: with_long(kept_parents) }
}

/// The access an operation needs on a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// The item leaves its folder (delete, recycle, rename, move): DELETE on it.
    Remove,
    /// Something new appears in the folder (a new folder, a rename's new name, a copy or a move into it): adding a
    /// file and a folder to the folder IFileOperation writes into, a link in its last component followed.
    Add,
}

/// What an operation of `kind` needs on each of its items and on the folder that gains something (the destination,
/// or a renamed item's own folder). Pure.
pub fn needs(kind: OpKind) -> (Option<Need>, Option<Need>) {
    match kind {
        OpKind::Recycle | OpKind::DeletePermanent => (Some(Need::Remove), None),
        OpKind::Rename | OpKind::Move => (Some(Need::Remove), Some(Need::Add)),
        OpKind::Copy | OpKind::NewFolder => (None, Some(Need::Add)),
        // Never run as such: an undo or a resume runs as the concrete kinds of its plan.
        OpKind::Undo | OpKind::Resume => (None, None),
    }
}

/// What the runner learns of one path before IFileOperation exists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Look {
    /// Its real path (8.3 aliases, substituted drives and links on the way resolved, and for Need::Add a link in its
    /// last component too); None when it cannot be opened.
    pub real: Option<WidePath>,
    /// It is the root of a volume, a volume mounted in a folder included.
    pub volume_root: bool,
    /// Windows refused the access the operation needs with the user's own rights.
    pub denied: bool,
}

/// The runner's seam for look (tests pass their own).
pub type LookFn = fn(&WidePath, Option<Need>) -> Look;

/// The form the shell is given (runner::parsing_form), NUL-terminated.
fn call_form(p: &WidePath) -> Vec<u16> {
    super::runner::parsing_form(p)
}

/// Opens `path` with `access` (never recalling a cloud file; a link in its last component followed only when
/// `follow`, else opened as itself); the handle or the error code.
fn open(path: &[u16], access: u32, follow: bool) -> Result<HANDLE, u32> {
    let mut flags = FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_NO_RECALL;
    if !follow {
        flags |= FILE_FLAG_OPEN_REPARSE_POINT;
    }
    // SAFETY: `path` is NUL-terminated and lives for the call; no security attributes, no template.
    let h = unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            flags,
            None,
        )
    };
    h.map_err(|e| (e.code().0 as u32) & 0xFFFF)
}

fn final_path(h: HANDLE) -> Option<WidePath> {
    let mut buf = vec![0u16; 1024];
    for _ in 0..2 {
        let flags = GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | VOLUME_NAME_DOS.0);
        // SAFETY: a live handle of this thread; the buffer is writable for its whole length.
        let n = unsafe { GetFinalPathNameByHandleW(h, &mut buf, flags) } as usize;
        if n == 0 {
            return None;
        }
        if n < buf.len() {
            return WidePath::new(buf.get(..n)?).ok();
        }
        buf.resize(n + 1, 0);
    }
    None
}

/// Which item `p` names now: its volume serial number and file index, read through a handle that may only read
/// attributes (a link in the last component opened as itself, a cloud file never recalled), closed at once. None when
/// it does not open or its file system gives no index.
pub fn item_key(p: &WidePath) -> Option<(u32, u64)> {
    let h = open(&call_form(p), FILE_READ_ATTRIBUTES.0, false).ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: a live handle of this thread; `info` is a writable struct of the declared type.
    let got = unsafe { GetFileInformationByHandle(h, &mut info) };
    // SAFETY: opened above, closed once.
    let _ = unsafe { CloseHandle(h) };
    got.ok()?;
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    (index != 0).then_some((info.dwVolumeSerialNumber, index))
}

fn is_volume_root(form: &[u16], p: &WidePath) -> bool {
    let mut buf = vec![0u16; 1024];
    // SAFETY: `form` is NUL-terminated; the buffer is writable for its whole length.
    if unsafe { GetVolumePathNameW(PCWSTR(form.as_ptr()), &mut buf) }.is_err() {
        return p.is_root();
    }
    let n = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    match buf.get(..n).and_then(|u| WidePath::new(u).ok()) {
        Some(v) => same_path(&v, p),
        None => p.is_root(),
    }
}

/// The system's look: one handle with the access `need` asks for (DELETE, or adding a file and a folder), its final
/// path, closed at once; when that access is refused, a second handle with no access at all gives the real path. For
/// Need::Add both handles follow a link in the folder's last component, so the real path and the rights are those of
/// the folder IFileOperation writes into; otherwise a link is opened as itself (an operation on a link acts on the
/// link). A dangling link or a path that cannot be opened has no real path.
pub fn look(p: &WidePath, need: Option<Need>) -> Look {
    let form = call_form(p);
    let follow = need == Some(Need::Add);
    let access = match need {
        Some(Need::Remove) => DELETE.0,
        Some(Need::Add) => FILE_ADD_FILE.0 | FILE_ADD_SUBDIRECTORY.0,
        None => 0,
    };
    let mut out = Look { volume_root: is_volume_root(&form, p), ..Look::default() };
    let h = match open(&form, access, follow) {
        Ok(h) => Some(h),
        Err(code) => {
            out.denied = access != 0 && code == ERROR_ACCESS_DENIED.0;
            if access != 0 {
                open(&form, 0, follow).ok()
            } else {
                None
            }
        }
    };
    if let Some(h) = h {
        out.real = final_path(h);
        // SAFETY: the handle opened above, closed once.
        let _ = unsafe { CloseHandle(h) };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> WidePath {
        WidePath::parse(s).unwrap()
    }

    fn places() -> Places {
        Places {
            sealed: vec![p(r"C:\Windows"), p(r"C:\Program Files"), p(r"C:\ProgramData")],
            kept: vec![p(r"C:\Users"), p(r"C:\Users\made-up"), p(r"C:\Users\made-up\Documents")],
            kept_parents: vec![p(r"C:\Users")],
        }
    }

    const ALL: [OpKind; 6] =
        [OpKind::Copy, OpKind::Move, OpKind::Recycle, OpKind::DeletePermanent, OpKind::Rename, OpKind::NewFolder];

    #[test]
    fn nothing_in_a_sealed_place_changes() {
        let pl = places();
        for path in
            [r"C:\Windows", r"c:\WINDOWS\System32\drivers\etc\hosts", r"C:\Program Files\App", r"C:\ProgramData\x"]
        {
            for kind in ALL {
                assert_eq!(pl.check(&p(path), kind), Err(Refusal::Root), "{path} {kind:?}");
            }
        }
        assert_eq!(pl.check(&p(r"C:\Windows. \win.ini"), OpKind::DeletePermanent), Err(Refusal::Root), "trailing dot");
        assert_eq!(pl.check(&p(r"C:\Windows \System32"), OpKind::NewFolder), Err(Refusal::Root), "trailing space");
        assert_eq!(pl.check(&p(r"C:\WindowsApps\x"), OpKind::DeletePermanent), Ok(()), "whole components only");
        assert_eq!(pl.check(&p(r"C:\Program Files (x86)\x"), OpKind::Rename), Ok(()), "only the folders it names");
    }

    #[test]
    fn kept_folders_stay_but_their_contents_may_change() {
        let pl = places();
        for path in [r"C:\Users", r"C:\Users\made-up", r"C:\Users\made-up\Documents", r"C:\Users\Someone Else"] {
            for kind in [OpKind::Move, OpKind::Recycle, OpKind::DeletePermanent, OpKind::Rename] {
                assert_eq!(pl.check(&p(path), kind), Err(Refusal::Root), "{path} {kind:?}");
            }
            for kind in [OpKind::Copy, OpKind::NewFolder] {
                assert_eq!(pl.check(&p(path), kind), Ok(()), "a kept folder may gain items: {path} {kind:?}");
            }
        }
        for kind in ALL {
            assert_eq!(pl.check(&p(r"C:\Users\made-up\Documents\notes.txt"), kind), Ok(()), "{kind:?}");
            assert_eq!(pl.check(&p(r"C:\Users\made-up\Projects"), kind), Ok(()), "{kind:?}");
        }
        assert_eq!(pl.check(&p(r"C:\Users\made-up\Documents."), OpKind::Recycle), Err(Refusal::Root));
        assert_eq!(pl.check(&p(r"C:\Users\Someone Else\x.txt"), OpKind::Recycle), Ok(()), "inside a profile");
    }

    #[test]
    fn an_item_that_holds_a_kept_or_sealed_place_stays() {
        let pl = Places { kept: vec![p(r"D:\Data\Documents")], ..places() };
        assert_eq!(pl.check(&p(r"D:\Data"), OpKind::DeletePermanent), Err(Refusal::Root));
        assert_eq!(pl.check(&p(r"D:\Data"), OpKind::Copy), Ok(()), "a copy of it takes nothing away");
        assert_eq!(pl.check(&p(r"D:\Data2"), OpKind::DeletePermanent), Ok(()));
    }

    #[test]
    fn the_names_windows_keeps_at_a_root() {
        let pl = Places::default();
        for path in [
            r"D:\$Recycle.Bin",
            r"D:\$WinREAgent\x",
            r"C:\System Volume Information",
            r"E:\recovery\x",
            r"C:\pagefile.sys",
            r"\\srv\share\$Recycle.Bin\S-1-5-21\$R1.txt",
            r"C:\Documents and Settings\x",
        ] {
            for kind in [OpKind::Recycle, OpKind::DeletePermanent, OpKind::Rename, OpKind::NewFolder, OpKind::Copy] {
                assert_eq!(pl.check(&p(path), kind), Err(Refusal::Root), "{path} {kind:?}");
            }
        }
        assert_eq!(pl.check(&p(r"C:\$Recycle.Bin\S-1-5-21\$R1.txt"), OpKind::Move), Ok(()), "a restore");
        assert_eq!(pl.check(&p(r"C:\$Recycle.Bin"), OpKind::Move), Err(Refusal::Root), "never the bin itself");
        assert_eq!(pl.check(&p(r"C:\$Recycle.Bin\S-1-5-21"), OpKind::Copy), Err(Refusal::Root), "nothing goes in");
        for ok in [r"D:\Data\$money", r"D:\Data\Recovery", r"D:\Boots", r"\\srv\share\x\pagefile.sys"] {
            assert_eq!(pl.check(&p(ok), OpKind::DeletePermanent), Ok(()), "{ok}: below the root");
        }
    }

    #[test]
    fn this_machine_has_its_places() {
        let pl = system();
        let win = std::env::var("SystemRoot").ok().and_then(|w| WidePath::parse(&w).ok());
        if let Some(w) = win {
            assert!(pl.sealed.iter().any(|s| same_path(s, &w)), "the Windows folder is sealed: {:?}", pl.sealed);
            assert_eq!(pl.check(&w, OpKind::NewFolder), Err(Refusal::Root));
        }
        let temp = WidePath::parse(&std::env::temp_dir().to_string_lossy()).unwrap();
        assert!(pl.kept.iter().any(|k| same_path(k, &temp)));
        assert!(!pl.kept_parents.is_empty() && pl.kept.len() > 6, "{pl:?}");
    }

    #[test]
    fn what_each_kind_needs() {
        assert_eq!(needs(OpKind::Recycle), (Some(Need::Remove), None));
        assert_eq!(needs(OpKind::DeletePermanent), (Some(Need::Remove), None));
        assert_eq!(needs(OpKind::Rename), (Some(Need::Remove), Some(Need::Add)));
        assert_eq!(needs(OpKind::Move), (Some(Need::Remove), Some(Need::Add)));
        assert_eq!(needs(OpKind::NewFolder), (None, Some(Need::Add)));
        assert_eq!(needs(OpKind::Copy), (None, Some(Need::Add)));
    }

    #[test]
    fn the_system_look_reads_and_changes_nothing() {
        let windows = std::env::var("SystemRoot").ok().and_then(|w| WidePath::parse(&w).ok());
        if let Some(w) = windows {
            let l = look(&w, None);
            assert!(l.real.as_ref().is_some_and(|r| same_path(r, &w)), "{l:?}");
            assert!(!l.volume_root && !l.denied);
            let drive = WidePath::new(w.units().get(..3).unwrap()).unwrap();
            assert!(look(&drive, None).volume_root);
        }
    }
}
