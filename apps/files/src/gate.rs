//! The real-data gate. REAL_DATA_MUTATIONS is on: every change the window asks for goes to the operations host, which
//! refuses the places it never changes (a volume's root, the Windows and program folders, the folders Windows keeps
//! at a volume's root, and the kept folders: ops/places.rs), the items the user's rights do not allow (before
//! IFileOperation, so no elevation prompt) and, in a debug build, everything outside FILES_TEST_ROOT. A permanent
//! delete still asks on the bar first. With the switch off, the window changes files only inside the test and live
//! roots under %TEMP%: every item and destination must lie in %TEMP%\mod-files-live-* or %TEMP%\mod-files-test-*,
//! and no component from that root down to the item may be a reparse point; the commands stay visible, disabled,
//! and their keys show the not-available notice. The switch is flipped, and reverted, in a commit of its own.

use windows::core::PCWSTR;
use windows::Win32::Globalization::{CompareStringOrdinal, CSTR_EQUAL};
use windows::Win32::Storage::FileSystem::{
    GetFileAttributesW, GetLongPathNameW, FILE_ATTRIBUTE_REPARSE_POINT, INVALID_FILE_ATTRIBUTES,
};

use crate::listing::WidePath;

/// On once the disposable job's records of the recycle classes, the conflict dialog and the mutations are green.
pub const REAL_DATA_MUTATIONS: bool = true;

/// On once the clipboard operations (Cut, Copy and Paste of files) have their recorded proofs on the disposable volumes
/// (disposable/paste.json). While it is false the three commands stay on the bar, disabled, and their chords show the
/// not-available notice. It is flipped, and reverted, in a commit of its own.
pub const PASTE_LIVE: bool = true;

/// The roots' name prefixes (P1-files-engine D2).
const ROOT_PREFIXES: [&str; 2] = ["mod-files-live-", "mod-files-test-"];

const BS: u16 = b'\\' as u16;

/// The system adapter of may_mutate_with: attributes from GetFileAttributesW, long forms from GetLongPathNameW.
pub fn may_mutate(paths: &[&WidePath]) -> bool {
    if REAL_DATA_MUTATIONS {
        return !paths.is_empty();
    }
    match WidePath::parse(&std::env::temp_dir().to_string_lossy()) {
        Ok(temp) => may_mutate_with(paths, &temp, &attrs_of, &long_of),
        Err(_) => false,
    }
}

/// may_mutate for the UI thread: a path that cannot lie in a root by its text alone (not under TEMP in its short or
/// long form, then a root-named folder) is refused by a string comparison, with no disk access; only a path that has
/// the shape of a root goes on to the gate's reads. (A share or a disconnected drive would block the thread.)
pub fn may_mutate_quick(paths: &[&WidePath]) -> bool {
    if REAL_DATA_MUTATIONS {
        return !paths.is_empty();
    }
    static TEMPS: std::sync::OnceLock<Vec<WidePath>> = std::sync::OnceLock::new();
    let temps = TEMPS.get_or_init(|| {
        let mut v = Vec::new();
        if let Ok(t) = WidePath::parse(&std::env::temp_dir().to_string_lossy()) {
            if let Some(l) = long_path(&t) {
                v.push(l);
            }
            v.push(t);
        }
        v
    });
    match WidePath::parse(&std::env::temp_dir().to_string_lossy()) {
        Ok(temp) => may_mutate_quick_with(paths, temps, &temp, &attrs_of, &long_of),
        Err(_) => false,
    }
}

/// The seam of may_mutate_quick: the text prefilter, then may_mutate_with.
pub fn may_mutate_quick_with(
    paths: &[&WidePath],
    temps: &[WidePath],
    temp: &WidePath,
    attrs: &dyn Fn(&WidePath) -> Option<u32>,
    long: &dyn Fn(&WidePath) -> Option<WidePath>,
) -> bool {
    may_have_root_shape(paths, temps) && may_mutate_with(paths, temp, attrs, long)
}

/// The pure prefilter of may_mutate_quick: every path starts with one of the TEMP forms and a root-named folder.
pub fn may_have_root_shape(paths: &[&WidePath], temps: &[WidePath]) -> bool {
    !paths.is_empty() && paths.iter().all(|p| temps.iter().any(|t| root_shape(p.units(), t.units()).is_some()))
}

/// The pure core. TMP may be an 8.3 form, so `temp` is compared in its long form too. Every path, in its long form,
/// must lie under `temp` in a root named mod-files-live-* or
/// mod-files-test-* (compared ordinally, ignoring case), and that root and every existing component below it down to
/// the path must not be a reparse point. A component that does not exist yet is not checked; its existing parent is.
/// An empty list, a path without a long form and a path outside the roots refuse the whole request.
pub fn may_mutate_with(
    paths: &[&WidePath],
    temp: &WidePath,
    attrs: &dyn Fn(&WidePath) -> Option<u32>,
    long: &dyn Fn(&WidePath) -> Option<WidePath>,
) -> bool {
    let Some(temp) = long(temp) else { return false };
    !paths.is_empty() && paths.iter().all(|p| long(p).is_some_and(|q| inside_a_root(&q, &temp, attrs)))
}

fn same_ci(a: &[u16], b: &[u16]) -> bool {
    // SAFETY: both slices are valid for their lengths; the call only reads them.
    a.len() == b.len() && unsafe { CompareStringOrdinal(a, b, true) } == CSTR_EQUAL
}

fn starts_ci(s: &[u16], prefix: &[u16]) -> bool {
    s.get(..prefix.len()).is_some_and(|head| same_ci(head, prefix))
}

/// The text after TEMP and its separator when the path starts with TEMP and the next component is named like a root
/// (mod-files-live-* or mod-files-test-*), with the length of that component. Pure: no disk is read.
fn root_shape<'a>(units: &'a [u16], t: &[u16]) -> Option<(&'a [u16], usize)> {
    if !starts_ci(units, t) {
        return None;
    }
    // After TEMP: one separator (already in TEMP when it is a drive root), then the root component.
    let rest = match units.get(t.len()..) {
        Some(r) if t.last() == Some(&BS) => r,
        Some([sep, r @ ..]) if *sep == BS => r,
        _ => return None,
    };
    let root_len = rest.iter().position(|&u| u == BS).unwrap_or(rest.len());
    let root = rest.get(..root_len).unwrap_or_default();
    let named = ROOT_PREFIXES.iter().any(|p| {
        let p: Vec<u16> = p.encode_utf16().collect();
        root.len() > p.len() && starts_ci(root, &p)
    });
    named.then_some((rest, root_len))
}

fn inside_a_root(q: &WidePath, temp: &WidePath, attrs: &dyn Fn(&WidePath) -> Option<u32>) -> bool {
    let units = q.units();
    let Some((rest, root_len)) = root_shape(units, temp.units()) else {
        return false;
    };
    // The root and every component below it, down to the item: no reparse point among those that exist.
    let first = units.len() - rest.len() + root_len;
    let mut ends: Vec<usize> =
        rest.iter().enumerate().filter(|(_, &u)| u == BS).map(|(i, _)| units.len() - rest.len() + i).collect();
    ends.push(units.len());
    ends.into_iter().filter(|&e| e >= first).all(|e| {
        let prefix = units.get(..e).and_then(|u| WidePath::new(u).ok());
        match prefix {
            Some(p) => attrs(&p).is_none_or(|a| a & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0),
            None => false,
        }
    })
}

/// GetFileAttributesW; None when the path does not exist (or cannot be read).
fn attrs_of(p: &WidePath) -> Option<u32> {
    let raw = p.raw();
    // SAFETY: raw is NUL-terminated and lives for the call.
    let a = unsafe { GetFileAttributesW(PCWSTR(raw.as_ptr())) };
    (a != INVALID_FILE_ATTRIBUTES).then_some(a)
}

/// The long form: GetLongPathNameW of the longest existing prefix, the rest appended as written.
fn long_of(p: &WidePath) -> Option<WidePath> {
    let mut base = p.clone();
    let mut tail: Vec<Vec<u16>> = Vec::new();
    while attrs_of(&base).is_none() {
        tail.push(base.file_name()?.to_vec());
        base = base.parent()?;
    }
    let mut long = long_path(&base)?;
    for name in tail.iter().rev() {
        long = long.join(name).ok()?;
    }
    Some(long)
}

/// GetLongPathNameW of a path that exists: every 8.3 alias in it replaced by the long name; None when it fails.
pub(crate) fn long_path(p: &WidePath) -> Option<WidePath> {
    let raw = p.raw();
    let mut buf = vec![0u16; 1024];
    // SAFETY: raw is NUL-terminated; buf is writable for its length.
    let mut n = unsafe { GetLongPathNameW(PCWSTR(raw.as_ptr()), Some(&mut buf)) } as usize;
    if n > buf.len() {
        buf = vec![0u16; n];
        // SAFETY: as above, with the size the first call asked for.
        n = unsafe { GetLongPathNameW(PCWSTR(raw.as_ptr()), Some(&mut buf)) } as usize;
    }
    if n == 0 || n > buf.len() {
        return None;
    }
    WidePath::new(buf.get(..n)?).ok()
}
