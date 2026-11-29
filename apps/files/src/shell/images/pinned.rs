//! A local file opened once and then read through that handle only, for the shell host's icons. A shortcut and the
//! file its icon comes from are opened here and never reopened by name, so neither can be swapped between the check
//! and the read for a link, a remote file or another file. The open does not follow a reparse point in the last
//! component, asks for no recall of a dehydrated file, and shares reading only: while it is held no writer or deleter
//! can open the file and it cannot be renamed. The handle is then judged by itself: a disk file whose attributes pass
//! attrs_allow_icon and that is no folder, at a final path (GetFinalPathNameByHandleW) that passes may_load_icon_from
//! and is of one of the kinds asked. The caller's check by name runs before the open, so a path on a share or a
//! removable drive is never opened at all.

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use oled_trust::frame::files::WidePath;
use windows::core::PCWSTR;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FileAttributeTagInfo, GetFileInformationByHandleEx, GetFileSizeEx, GetFileType,
    GetFinalPathNameByHandleW, ReadFile, FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_OPEN_NO_RECALL,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_NAME_NORMALIZED, FILE_SHARE_READ, FILE_TYPE_DISK,
    GETFINALPATHNAMEBYHANDLE_FLAGS, OPEN_EXISTING, VOLUME_NAME_DOS,
};
use windows::Win32::System::IO::{OVERLAPPED, OVERLAPPED_0, OVERLAPPED_0_0};

use super::iconres::ReadAt;
use super::{attrs_allow_icon, ext_whole, may_load_icon_from};
use crate::drives::DriveKind;

/// An open, judged file (see the module text) and its final path.
pub struct Pinned {
    handle: OwnedHandle,
    size: u64,
    path: WidePath,
}

impl Pinned {
    /// Opens `p` once and judges the handle: None when the open or any check fails. `drive_kind` judges the final
    /// path's drive.
    pub fn open(p: &WidePath, kinds: &[&str], drive_kind: impl Fn(u16) -> DriveKind) -> Option<Pinned> {
        let raw = p.raw();
        // FILE_FLAG_OPEN_NO_RECALL has the bit of SECURITY_SQOS_PRESENT: a pipe would get an anonymous client (the
        // check by name before the open refuses every pipe and device path anyway).
        let flags = FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL;
        // SAFETY: a NUL-terminated path alive for the call; no security attributes, no template.
        let h = unsafe {
            CreateFileW(PCWSTR(raw.as_ptr()), FILE_GENERIC_READ.0, FILE_SHARE_READ, None, OPEN_EXISTING, flags, None)
        }
        .ok()?;
        // SAFETY: a fresh handle, owned by nothing else.
        let handle = unsafe { OwnedHandle::from_raw_handle(h.0) };
        let h = HANDLE(handle.as_raw_handle());
        // SAFETY: an open handle.
        if unsafe { GetFileType(h) } != FILE_TYPE_DISK {
            return None;
        }
        let mut tag = FILE_ATTRIBUTE_TAG_INFO::default();
        let tag_size = size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32;
        // SAFETY: an open handle; a writable struct of the size given.
        unsafe { GetFileInformationByHandleEx(h, FileAttributeTagInfo, std::ptr::from_mut(&mut tag).cast(), tag_size) }
            .ok()?;
        if !handle_attrs_ok(tag.FileAttributes) {
            return None;
        }
        let mut size = 0i64;
        // SAFETY: an open handle and a writable size.
        unsafe { GetFileSizeEx(h, &mut size) }.ok()?;
        let path = final_path_ok(&final_path(h)?, kinds, drive_kind)?;
        Some(Pinned { handle, size: u64::try_from(size).ok()?, path })
    }

    /// The final path of the open file, without its `\\?\` prefix.
    pub fn path(&self) -> &WidePath {
        &self.path
    }

    /// The whole file; None when it is larger than `max` or a read fails.
    pub fn read_all(&self, max: u64) -> Option<Vec<u8>> {
        if self.size > max {
            return None;
        }
        let mut v = vec![0; usize::try_from(self.size).ok()?];
        self.read_at(0, &mut v).then_some(v)
    }
}

impl ReadAt for Pinned {
    fn size(&self) -> u64 {
        self.size
    }

    fn read_at(&self, off: u64, buf: &mut [u8]) -> bool {
        let h = HANDLE(self.handle.as_raw_handle());
        let mut done = 0usize;
        while let Some(rest) = buf.get_mut(done..).filter(|r| !r.is_empty()) {
            let Some(at) = off.checked_add(done as u64) else { return false };
            let offset = OVERLAPPED_0_0 { Offset: at as u32, OffsetHigh: (at >> 32) as u32 };
            let mut ov = OVERLAPPED { Anonymous: OVERLAPPED_0 { Anonymous: offset }, ..Default::default() };
            let mut n = 0u32;
            // SAFETY: an open synchronous handle; a writable buffer whose length is passed, a writable count, and an
            // OVERLAPPED that only gives the offset (the read ends before the call returns).
            let ok = unsafe { ReadFile(h, Some(rest), Some(&raw mut n), Some(&raw mut ov)) }.is_ok();
            if !ok || n == 0 {
                return false;
            }
            done += n as usize;
        }
        true
    }
}

/// The attribute rule of a pinned file: attrs_allow_icon's (no reparse point, nothing offline or dehydrated), and no
/// folder.
pub fn handle_attrs_ok(attrs: u32) -> bool {
    const DIRECTORY: u32 = 0x10;
    attrs_allow_icon(attrs) && attrs & DIRECTORY == 0
}

/// The final-path rule of a pinned file, on GetFinalPathNameByHandleW's text: may_load_icon_from (a fixed drive
/// through `drive_kind`, no share, device or volume name) and a kind of `kinds`. The path without its prefix, or None.
pub fn final_path_ok(final_units: &[u16], kinds: &[&str], drive_kind: impl Fn(u16) -> DriveKind) -> Option<WidePath> {
    if !may_load_icon_from(final_units, drive_kind) {
        return None;
    }
    let p = WidePath::new(final_units).ok()?;
    kinds.contains(&ext_whole(&p).as_str()).then_some(p)
}

/// GetFinalPathNameByHandleW (normalized, DOS volume names) of an open handle.
fn final_path(h: HANDLE) -> Option<Vec<u16>> {
    let mut buf = vec![0u16; 512];
    for _ in 0..2 {
        let flags = GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | VOLUME_NAME_DOS.0);
        // SAFETY: an open handle; `buf` is writable for its whole length.
        let n = unsafe { GetFinalPathNameByHandleW(h, &mut buf, flags) } as usize;
        if n == 0 {
            return None;
        }
        if n < buf.len() {
            buf.truncate(n);
            return Some(buf);
        }
        buf = vec![0u16; n + 1];
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use std::os::windows::ffi::OsStrExt;

    use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_WRITE, FILE_SHARE_WRITE};

    use super::*;
    use crate::testkit::TempRoot;

    /// A handle on `p` with write access, as a program writing the file holds one (nothing is written); None when
    /// the file cannot be opened that way.
    pub(crate) fn try_writer(p: &std::path::Path) -> Option<OwnedHandle> {
        let w: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
        let (access, none) = (FILE_GENERIC_WRITE.0, FILE_FLAGS_AND_ATTRIBUTES(0));
        // SAFETY: a NUL-terminated path alive for the call; no security attributes, no template.
        let h = unsafe { CreateFileW(PCWSTR(w.as_ptr()), access, share, None, OPEN_EXISTING, none, None) };
        // SAFETY: a fresh handle, owned by nothing else.
        h.ok().map(|h| unsafe { OwnedHandle::from_raw_handle(h.0) })
    }

    fn fixed(_: u16) -> DriveKind {
        DriveKind::Fixed
    }

    fn wide(p: &std::path::Path) -> WidePath {
        WidePath::parse(&p.to_string_lossy()).expect("a temp path")
    }

    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn a_pinned_file_is_read_through_its_handle() {
        let root = TempRoot::new("pinned-read");
        let bytes: Vec<u8> = (0..=255u8).cycle().take(70_000).collect();
        let p = wide(&root.file("art.ico", &bytes));
        let f = Pinned::open(&p, &["ico"], fixed).expect("pinned");
        assert_eq!(f.size(), 70_000);
        assert_eq!(f.read_all(1 << 20).as_deref(), Some(bytes.as_slice()));
        assert_eq!(f.read_all(69_999), None, "larger than asked");
        let mut part = [0u8; 4];
        assert!(f.read_at(69_996, &mut part));
        assert_eq!(part, [bytes[69_996], bytes[69_997], bytes[69_998], bytes[69_999]]);
        assert!(!f.read_at(69_997, &mut part), "past the end");
        assert!(!f.read_at(u64::MAX - 1, &mut part));
        assert_eq!(f.path().file_name(), p.file_name(), "the final path names the file");
        assert!(Pinned::open(&p, &["exe", "dll"], fixed).is_none(), "the kind is judged on the final path");
        assert!(Pinned::open(&p, &["ico"], |_| DriveKind::Removable).is_none(), "and its drive");
    }

    /// While the file is pinned it cannot be renamed, replaced or opened for writing (nor deleted), so what was judged
    /// is what is read; a file another process holds open for writing is not pinned at all.
    #[test]
    fn a_pinned_file_cannot_be_swapped() {
        let root = TempRoot::new("pinned-swap");
        let p = wide(&root.file("art.ico", b"icon"));
        root.file("other.ico", b"other");
        let f = Pinned::open(&p, &["ico"], fixed).expect("pinned");
        assert!(root.try_rename("art.ico", "moved.ico").is_err(), "renamed away");
        assert!(root.try_rename("other.ico", "art.ico").is_err(), "replaced");
        assert!(try_writer(&root.at("art.ico")).is_none(), "opened for writing");
        assert_eq!(f.read_all(64).as_deref(), Some(b"icon".as_slice()));
        drop(f);
        let writer = try_writer(&root.at("art.ico")).expect("a writer");
        assert!(Pinned::open(&p, &["ico"], fixed).is_none(), "a file open for writing");
        drop(writer);
        assert!(Pinned::open(&p, &["ico"], fixed).is_some());
    }

    /// A folder, a junction and a symbolic link are never pinned: the open does not follow the last component.
    #[test]
    fn folders_and_links_are_not_pinned() {
        let root = TempRoot::new("pinned-links");
        let target = root.dir("target");
        root.dir("folder.ico");
        root.junction("joined.ico", &target);
        let art = root.file("art.ico", b"icon");
        for name in ["folder.ico", "joined.ico", "missing.ico"] {
            assert!(Pinned::open(&wide(&root.at(name)), &["ico"], fixed).is_none(), "{name}");
        }
        if root.file_symlink("linked.ico", &art) {
            assert!(Pinned::open(&wide(&root.at("linked.ico")), &["ico"], fixed).is_none(), "a symbolic link");
        } else {
            eprintln!("folders_and_links_are_not_pinned: no right to make a symbolic link here, that case is skipped");
        }
    }

    /// C: is fixed, every other drive removable.
    fn c_fixed(letter: u16) -> DriveKind {
        if letter == u16::from(b'C') {
            DriveKind::Fixed
        } else {
            DriveKind::Removable
        }
    }

    #[test]
    fn final_path_rules() {
        let ok = |s: &str| final_path_ok(&units(s), &["ico", "exe"], c_fixed);
        assert_eq!(ok(r"\\?\C:\made-up\a.ico").map(|p| p.to_string_lossy()), Some(r"C:\made-up\a.ico".to_string()));
        assert!(ok(r"\\?\C:\made-up\A.EXE").is_some());
        for bad in [
            r"\\?\E:\made-up\a.ico",
            r"\\?\UNC\server-made-up\share\a.ico",
            r"\\?\Volume{00000000-0000-0000-0000-000000000000}\a.ico",
            r"\\?\GLOBALROOT\Device\made-up\a.ico",
            r"\\?\C:\made-up\a.lnk",
            r"\\?\C:\made-up\a.ico.",
            r"\\?\C:\made-up\a.ico:stream",
            r"\\?\C:\made-up\photos.{0AFACED1-E828-11D1-9187-B532F1E9575D}\a.ico",
            "",
        ] {
            assert!(ok(bad).is_none(), "{bad}");
        }
        assert!(handle_attrs_ok(0x20) && handle_attrs_ok(0x1) && handle_attrs_ok(0x80));
        for bad in [0x10, 0x420, 0x1020, 0x4_0020, 0x40_0020] {
            assert!(!handle_attrs_ok(bad), "{bad:#x}");
        }
    }
}
