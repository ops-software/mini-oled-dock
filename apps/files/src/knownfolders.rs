//! The current user's known folders (Desktop, Downloads, Documents, Pictures, Music, Videos and the profile): read once
//! per process through SHGetKnownFolderPath on a background job, kept in session.json so the next start knows them
//! before its first frame, and matched by path (never by name) wherever a folder draws its art: the list, the tabs,
//! the sidebar and Home. The drive that holds the Windows folder rides along: its root draws the system drive.

use std::collections::BTreeMap;

use oled_ui::art::Art;
use windows::core::PWSTR;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Profile,
    FOLDERID_Videos, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
};

use crate::listing::WidePath;
use crate::ops::checks::same_path;

/// A known folder of the current user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KnownName {
    Desktop,
    Downloads,
    Documents,
    Pictures,
    Music,
    Videos,
    Profile,
}

impl KnownName {
    /// Every name, in the order of the read.
    pub const ALL: [KnownName; 7] = [
        KnownName::Desktop,
        KnownName::Downloads,
        KnownName::Documents,
        KnownName::Pictures,
        KnownName::Music,
        KnownName::Videos,
        KnownName::Profile,
    ];

    /// The art the folder draws; None for the profile, which draws the plain folder.
    pub fn art(self) -> Option<Art> {
        Some(match self {
            KnownName::Desktop => Art::Desktop,
            KnownName::Downloads => Art::Downloads,
            KnownName::Documents => Art::Documents,
            KnownName::Pictures => Art::Pictures,
            KnownName::Music => Art::Music,
            KnownName::Videos => Art::Videos,
            KnownName::Profile => return None,
        })
    }

    /// The name's key in session.json ("downloads").
    pub fn key(self) -> &'static str {
        match self {
            KnownName::Desktop => "desktop",
            KnownName::Downloads => "downloads",
            KnownName::Documents => "documents",
            KnownName::Pictures => "pictures",
            KnownName::Music => "music",
            KnownName::Videos => "videos",
            KnownName::Profile => "profile",
        }
    }

    /// The name of a session.json key.
    pub fn from_key(key: &str) -> Option<KnownName> {
        KnownName::ALL.into_iter().find(|n| n.key() == key)
    }
}

/// The known folders' paths and the letter of the drive holding the Windows folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KnownFolders {
    list: Vec<(KnownName, WidePath)>,
    system_drive: Option<u8>,
}

impl KnownFolders {
    /// `system_drive` is upper-cased.
    pub fn new(list: Vec<(KnownName, WidePath)>, system_drive: Option<u8>) -> KnownFolders {
        KnownFolders { list, system_drive: system_drive.map(|d| d.to_ascii_uppercase()) }
    }

    /// The paths session.json kept from an earlier read (unknown keys and paths that do not parse are skipped).
    pub fn from_session(known: &BTreeMap<String, String>, system_drive: Option<u8>) -> KnownFolders {
        let list =
            KnownName::ALL.into_iter().filter_map(|n| Some((n, WidePath::parse(known.get(n.key())?).ok()?))).collect();
        KnownFolders::new(list, system_drive)
    }

    pub fn list(&self) -> &[(KnownName, WidePath)] {
        &self.list
    }

    /// The letter of the drive that holds the Windows folder, upper case.
    pub fn system_drive(&self) -> Option<u8> {
        self.system_drive
    }

    /// The known folder at `p`: the same path, compared without case. A folder that only has a known folder's name
    /// is not one.
    pub fn name_of(&self, p: &WidePath) -> Option<KnownName> {
        self.list.iter().find(|(_, k)| same_path(k, p)).map(|(n, _)| *n)
    }

    /// The known folders with art directly inside `dir`: their names in lower case (for a compare without case), and
    /// their art.
    pub fn arts_inside(&self, dir: &WidePath) -> Vec<(String, Art)> {
        self.list
            .iter()
            .filter(|(_, k)| k.parent().is_some_and(|p| same_path(&p, dir)))
            .filter_map(|(n, k)| Some((String::from_utf16_lossy(k.file_name()?).to_lowercase(), n.art()?)))
            .collect()
    }
}

/// The art of the folder named `name` (WTF-8) inside a folder whose known children are `inside`
/// (KnownFolders::arts_inside): a known folder's own, else None. Allocates nothing (it runs for every folder row
/// painted); a name that is not valid Unicode is no known folder's.
pub fn art_by_child_name(inside: &[(String, Art)], name: &[u8]) -> Option<Art> {
    if inside.is_empty() {
        return None;
    }
    let name = std::str::from_utf8(name).ok()?;
    let lower = || name.chars().flat_map(char::to_lowercase);
    inside.iter().find(|(n, _)| lower().eq(n.chars())).map(|(_, a)| *a)
}

/// The read of the background job: SHGetKnownFolderPath for every name, the ones that exist.
pub fn read() -> Vec<(KnownName, WidePath)> {
    let ids = [
        (KnownName::Desktop, &FOLDERID_Desktop),
        (KnownName::Downloads, &FOLDERID_Downloads),
        (KnownName::Documents, &FOLDERID_Documents),
        (KnownName::Pictures, &FOLDERID_Pictures),
        (KnownName::Music, &FOLDERID_Music),
        (KnownName::Videos, &FOLDERID_Videos),
        (KnownName::Profile, &FOLDERID_Profile),
    ];
    let mut out = Vec::new();
    for (name, id) in ids {
        // SAFETY: a known folder id and default flags; the returned string is freed below.
        let Ok(p): Result<PWSTR, _> = (unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }) else { continue };
        // SAFETY: `p` is the NUL-terminated string returned by the call above, read once.
        let units: Vec<u16> = unsafe { p.as_wide() }.to_vec();
        // SAFETY: allocated with CoTaskMemAlloc by SHGetKnownFolderPath; not used afterwards.
        unsafe { CoTaskMemFree(Some(p.0 as *const std::ffi::c_void)) };
        if let Ok(path) = WidePath::new(&units) {
            out.push((name, path));
        }
    }
    out
}

/// The letter of the drive holding the Windows folder (GetSystemWindowsDirectoryW, no file is touched), upper case.
pub fn system_drive() -> Option<u8> {
    let mut buf = [0u16; 260];
    // SAFETY: a writable buffer whose length the call reads from the slice.
    let n = unsafe { GetSystemWindowsDirectoryW(Some(&mut buf)) } as usize;
    match buf.get(..n.min(buf.len())) {
        Some([l, c, ..]) if *c == u16::from(b':') => {
            u8::try_from(*l).ok().filter(u8::is_ascii_alphabetic).map(|b| b.to_ascii_uppercase())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wp(s: &str) -> WidePath {
        WidePath::parse(s).expect("a made-up path parses")
    }

    #[test]
    fn keys_round_trip() {
        for n in KnownName::ALL {
            assert_eq!(KnownName::from_key(n.key()), Some(n));
        }
        assert_eq!(KnownName::from_key("Downloads"), None, "session.json keys are lower case");
    }

    #[test]
    fn matched_by_path_without_case() {
        let k = KnownFolders::new(vec![(KnownName::Downloads, wp(r"C:\Users\made-up\Downloads"))], Some(b'c'));
        assert_eq!(k.system_drive(), Some(b'C'));
        assert_eq!(k.name_of(&wp(r"c:\users\MADE-UP\downloads")), Some(KnownName::Downloads));
        assert_eq!(k.name_of(&wp(r"D:\Downloads")), None, "the name alone is not the folder");
        let inside = k.arts_inside(&wp(r"C:\USERS\made-up"));
        assert_eq!(art_by_child_name(&inside, b"downloads"), Some(Art::Downloads));
        assert_eq!(art_by_child_name(&inside, b"Documents"), None);
        assert!(k.arts_inside(&wp(r"D:\")).is_empty());
    }

    #[test]
    fn the_profile_has_no_art_of_its_own() {
        let k = KnownFolders::new(vec![(KnownName::Profile, wp(r"C:\Users\made-up"))], None);
        assert_eq!(k.name_of(&wp(r"C:\Users\made-up")), Some(KnownName::Profile));
        assert!(k.arts_inside(&wp(r"C:\Users")).is_empty());
    }

    #[test]
    fn from_session_skips_what_does_not_parse() {
        let mut m = BTreeMap::new();
        m.insert("videos".to_string(), r"D:\made-up\Videos".to_string());
        m.insert("unknown".to_string(), r"D:\x".to_string());
        m.insert("music".to_string(), "not a path".to_string());
        let k = KnownFolders::from_session(&m, Some(b'C'));
        assert_eq!(k.list(), &[(KnownName::Videos, wp(r"D:\made-up\Videos"))]);
    }
}
