//! Icons and thumbnails in the shell host (SH9): per item, IShellItemImageFactory::GetImage of the asked size inside a
//! crumbs guard, the bitmap read to premultiplied BGRA (decor::gdi), one Icon or Thumb frame per item that worked,
//! then ReqDone. A shortcut's icon is read without the shell's link handling: the link file is read through one
//! handle and parsed from its bytes (lnk), never resolved and never bound to the namespace, and its icon is read as
//! data (iconres) through one handle on a local file that passes the same checks as any item, by name before the open
//! and on the handle after it (pinned; link_icon_with). Work of a generation that CancelGen dropped stops between
//! items. A bitmap larger than MAX_PIXELS_SIDE is skipped (GetImage returns the asked size; a larger one is a broken
//! handler). In a debug build with FILES_FAULT_DLL and the fault point "icon" or "thumb", the fault DLL's
//! FaultIcon::Extract or FaultThumb::GetThumbnail runs in the same guard instead.

pub mod iconres;
pub mod lnk;
pub mod pinned;

use std::cell::RefCell;
use std::collections::HashMap;

use crate::drives::DriveKind;
use oled_trust::frame::files::{CallKind, Gen, ItemRef, Pixels, ReqId, ShellEvt, WidePath, MAX_PIXELS_SIDE};
use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Globalization::{MultiByteToWideChar, CP_ACP, MB_ERR_INVALID_CHARS};
use windows::Win32::Graphics::Gdi::{DeleteObject, HBITMAP, HGDIOBJ};
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetFileAttributesW, INVALID_FILE_ATTRIBUTES};
use windows::Win32::System::Com::{IBindCtx, STGM_READ};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows::Win32::System::WindowsProgramming::GetPrivateProfileStringW;
use windows::Win32::UI::Shell::{
    IExtractIconW, IInitializeWithItem, IShellItem, IShellItemImageFactory, IThumbnailProvider,
    SHCreateItemFromParsingName, SIIGBF, SIIGBF_ICONONLY, SIIGBF_INCACHEONLY, SIIGBF_THUMBNAILONLY, WTS_ALPHATYPE,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconFromResourceEx, DestroyIcon, HICON, LR_DEFAULTCOLOR};

use crate::decor::gdi::{self, Bgra};
use crate::gate;
use crate::shell::crumbs;
use crate::shell::host::{self, fault, HostCfg};
use crate::shell::writer::Writer;
use lnk::{LinkParts, LinkText};
use pinned::Pinned;

/// Whether an image may be loaded from the item at `path` (UTF-16, no NUL): only `X:\...` or `\\?\X:\...` on a drive
/// of kind Fixed. UNC, `\\?\UNC\`, device paths (`\\.\`, `\\?\GLOBALROOT`), WebDAV shares, any `scheme:`, relative
/// paths, a stream name and an unexpanded `%` are refused, so no image load can reach a remote server or a device.
/// So is a component ending in a dot or a space (Win32 parsing drops them: `a.lnk.` would load `a.lnk`, a folder
/// `x.` is read as `x`), and a component whose last extension is a class id: the shell binds `photos.{CLSID}` to that
/// class although the file system lists a plain folder (a folder shortcut sends every path through it to its target).
pub fn may_load_icon_from(path: &[u16], drive_kind: impl Fn(u16) -> DriveKind) -> bool {
    const BS: u16 = b'\\' as u16;
    const LBRACE: u16 = b'{' as u16;
    let long = [BS, BS, b'?' as u16, BS];
    let rest = if path.starts_with(&long) { &path[4..] } else { path };
    let [letter, colon, sep, tail @ ..] = rest else { return false };
    let ascii_letter = u8::try_from(*letter).is_ok_and(|b| b.is_ascii_alphabetic());
    if !ascii_letter || *colon != u16::from(b':') || *sep != BS || tail.is_empty() {
        return false;
    }
    // A second colon names a stream; a percent sign is an unexpanded variable; a slash is not a path this host takes.
    if tail.iter().any(|&u| u == u16::from(b':') || u == u16::from(b'%') || u == u16::from(b'/') || u == 0) {
        return false;
    }
    for c in tail.split(|&u| u == BS) {
        let class_id = c.iter().rposition(|&u| u == u16::from(b'.')).is_some_and(|d| c.get(d + 1) == Some(&LBRACE));
        if class_id || c.last().is_some_and(|&u| u == u16::from(b'.') || u == u16::from(b' ')) {
            return false;
        }
    }
    drive_kind(*letter) == DriveKind::Fixed
}

/// Whether the attributes of an item allow its image to be loaded: no customised folder (the shell reads desktop.ini
/// only for a folder with the read-only or system attribute), no reparse point (a link can point at a remote file),
/// nothing offline or dehydrated (loading would download it).
pub fn attrs_allow_icon(attrs: u32) -> bool {
    const READONLY_OR_SYSTEM: u32 = 0x1 | 0x4;
    const DIRECTORY: u32 = 0x10;
    const REPARSE_POINT: u32 = 0x400;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    let customised = attrs & DIRECTORY != 0 && attrs & READONLY_OR_SYSTEM != 0;
    !customised && attrs & (REPARSE_POINT | OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) == 0
}

/// The only kinds whose per-item icon the host loads: files whose icon is inside the file itself, so the icon location
/// is the item and the checks below judge it. Every other item keeps its class icon. The UI asks only for these
/// (icons::wants_item_icon reads this list).
pub const OWN_ICON_EXTS: [&str; 5] = ["exe", "ico", "scr", "cur", "ani"];

/// Shortcuts: the one kind outside OWN_ICON_EXTS whose per-item icon the UI asks for. The link file itself passes the
/// checks of any item; the host then reads it through one handle and parses its bytes (read_link: no shell link
/// object, so nothing is resolved, bound or reached on the network) and reads an icon only from a location of
/// LINK_ICON_SOURCES that passes the same checks (extract_icon).
pub const LINK_EXT: &str = "lnk";

/// The kinds a shortcut's icon may be extracted from: files read as data (the icon resources of a PE file, or an icon
/// file), never loaded. A 16-bit icon library gives no icon.
pub const LINK_ICON_SOURCES: [&str; 4] = ["exe", "dll", "ico", "icl"];

/// What the host reads from a link file: its icon location (empty when it names none) with its index, and its target
/// path as written (environment variables unexpanded; empty when the link names no local path that can be learned
/// without the shell namespace: a link known only by its item-ID list, or only on a share).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkFacts {
    pub icon: Vec<u16>,
    pub index: i32,
    pub target: Vec<u16>,
}

/// The file a shortcut's icon would come from, and its index: the icon location when the link names one, else its
/// target (its icon is the target's own, index 0); environment variables expanded through `expand`. None when the
/// link names neither, or the result is not an absolute path.
pub fn link_icon_source(facts: &LinkFacts, expand: impl Fn(&[u16]) -> Vec<u16>) -> Option<(WidePath, i32)> {
    let (raw, index) = if !facts.icon.is_empty() {
        (&facts.icon, facts.index)
    } else if !facts.target.is_empty() {
        (&facts.target, 0)
    } else {
        return None;
    };
    let units = expand(raw);
    WidePath::new(&units).ok().map(|p| (p, index))
}

/// A shortcut's icon with the host's seams: `read` parses the link (never resolving it), `expand` expands variables,
/// `check` is allowed_with's rule for LINK_ICON_SOURCES, and `extract` reads the icon of a location that passed it.
/// Nothing is extracted from a location the check refuses (a share, a URL, a device, a removable or network drive, a
/// link or offline component), nor when the link names no location.
pub fn link_icon_with(
    link: &WidePath,
    read: impl FnOnce(&WidePath) -> Option<LinkFacts>,
    expand: impl Fn(&[u16]) -> Vec<u16>,
    check: impl FnOnce(&WidePath) -> bool,
    extract: impl FnOnce(&WidePath, i32) -> Option<Bgra>,
) -> Option<Bgra> {
    let facts = read(link)?;
    let (at, index) = link_icon_source(&facts, expand)?;
    if !check(&at) {
        return None;
    }
    extract(&at, index)
}

/// Thumbnails (no caller yet): extensions whose image the shell builds from a location named inside the file (a
/// shortcut's target, a console's icon element, a command file's IconFile, a connector's iconReference, a theme's
/// wallpaper). A class id (`name.{CLSID}`) is refused by may_load_icon_from in every component. The first caller of
/// Thumbs replaces this list with a reviewed allowlist.
fn names_other_location(ext: &str) -> bool {
    const KINDS: [&str; 14] = [
        "lnk",
        "url",
        "appref-ms",
        "msc",
        "library-ms",
        "search-ms",
        "website",
        "cpl",
        "pif",
        "scf",
        "searchconnector-ms",
        "theme",
        "themepack",
        "deskthemepack",
    ];
    KINDS.contains(&ext)
}

/// The extension of a path's last component, lower case and whole (crumbs::ext_of cuts it for its slot).
pub fn ext_whole(p: &WidePath) -> String {
    let name = p.file_name().map(String::from_utf16_lossy).unwrap_or_default();
    name.rfind('.').and_then(|dot| name.get(dot + 1..)).map(str::to_lowercase).unwrap_or_default()
}

/// GetDriveTypeW of a letter, as a DriveKind.
fn drive_kind(letter: u16) -> DriveKind {
    let root = [letter, u16::from(b':'), u16::from(b'\\'), 0];
    // SAFETY: a NUL-terminated drive root.
    match unsafe { GetDriveTypeW(windows::core::PCWSTR(root.as_ptr())) } {
        2 => DriveKind::Removable,
        3 => DriveKind::Fixed,
        4 => DriveKind::Network,
        5 => DriveKind::Optical,
        6 => DriveKind::Ram,
        _ => DriveKind::Unknown,
    }
}

/// The check that runs before any load, in this order: the kind, the pure location rule, then every folder above the
/// item from the drive root down through `is_junction` (folder_is_junction: a link, offline or dehydrated folder, or
/// one the shell parser would leave the file system at), so that each folder is read only through folders already
/// judged plain and nothing is read through a link (reading the attributes of a UNC or WebDAV path opens a session by
/// itself), and only then the item's own attributes through `attrs_of` and the location rule again on the long form
/// of the item's folder through `long_of` (the shell parser reads the long name of every folder, so an 8.3 alias such
/// as PHOTOS would hide `photos.{CLSID}`; no long form refuses; the item's own name is the listing's long name). Only a
/// file, never a folder: a folder's thumbnail is made from the items inside it, which this check never saw, and
/// `name.{CLSID}` is a junction whose image comes from that class. Icons: a kind in OWN_ICON_EXTS. Thumbnails: no kind
/// that names another location.
pub fn allowed_with(
    p: &WidePath,
    is_thumb: bool,
    drive_kind: impl Fn(u16) -> DriveKind,
    attrs_of: impl Fn(&WidePath) -> Option<u32>,
    is_junction: impl Fn(&WidePath) -> bool,
    long_of: impl Fn(&WidePath) -> Option<WidePath>,
) -> bool {
    let ext = ext_whole(p);
    let kind_ok = if is_thumb { !names_other_location(&ext) } else { OWN_ICON_EXTS.contains(&ext.as_str()) };
    kind_ok && location_allowed_with(p, drive_kind, attrs_of, is_junction, long_of)
}

/// The check before an item's icon is loaded (`run` without thumbnails): a shortcut's own location passes the item
/// rules under its own kind (LINK_EXT); every other item allowed_with's. The UI asks exactly for what this allows on a
/// local fixed drive (icons::wants_item_icon).
pub fn icon_allowed_with(
    p: &WidePath,
    drive_kind: impl Fn(u16) -> DriveKind,
    attrs_of: impl Fn(&WidePath) -> Option<u32>,
    is_junction: impl Fn(&WidePath) -> bool,
    long_of: impl Fn(&WidePath) -> Option<WidePath>,
) -> bool {
    if ext_whole(p) == LINK_EXT {
        allowed_kind_with(p, &[LINK_EXT], drive_kind, attrs_of, is_junction, long_of)
    } else {
        allowed_with(p, false, drive_kind, attrs_of, is_junction, long_of)
    }
}

/// allowed_with for a kind the caller has already judged: a shortcut itself (LINK_EXT), and the file its icon comes
/// from (LINK_ICON_SOURCES).
pub fn allowed_kind_with(
    p: &WidePath,
    kinds: &[&str],
    drive_kind: impl Fn(u16) -> DriveKind,
    attrs_of: impl Fn(&WidePath) -> Option<u32>,
    is_junction: impl Fn(&WidePath) -> bool,
    long_of: impl Fn(&WidePath) -> Option<WidePath>,
) -> bool {
    kinds.contains(&ext_whole(p).as_str()) && location_allowed_with(p, drive_kind, attrs_of, is_junction, long_of)
}

/// The location part of allowed_with: the pure rule, the folders above, the item's attributes and its long form.
fn location_allowed_with(
    p: &WidePath,
    drive_kind: impl Fn(u16) -> DriveKind,
    attrs_of: impl Fn(&WidePath) -> Option<u32>,
    is_junction: impl Fn(&WidePath) -> bool,
    long_of: impl Fn(&WidePath) -> Option<WidePath>,
) -> bool {
    const DIRECTORY: u32 = 0x10;
    if !may_load_icon_from(p.units(), &drive_kind) {
        return false;
    }
    let mut folders: Vec<WidePath> = std::iter::successors(p.parent(), WidePath::parent).collect();
    folders.reverse();
    if folders.iter().any(&is_junction) {
        return false;
    }
    if !attrs_of(p).is_some_and(|a| attrs_allow_icon(a) && a & DIRECTORY == 0) {
        return false;
    }
    let long = p.parent().and_then(|d| long_of(&d)).zip(p.file_name()).and_then(|(d, name)| d.join(name).ok());
    long.is_some_and(|q| may_load_icon_from(q.units(), &drive_kind))
}

/// Whether the shell parser binds the folder `dir` to a class instead of reading it from the file system, although the
/// file system lists a plain folder: a read-only or system folder (the only folders whose desktop.ini the shell reads)
/// whose desktop.ini names a CLSID or CLSID2 in [.ShellClassInfo]. A folder shortcut of that kind sends every path
/// through it to its target, a remote share too, and so does a folder that is a link (a symbolic link can name a
/// share). The facts are read in junction_from's order: the folder's attributes (GetFileAttributesW does not follow a
/// link), those of its desktop.ini, and only for a plain file its two keys.
pub fn folder_is_junction(dir: &WidePath) -> bool {
    let raw = dir.raw();
    let mut ini = raw.clone();
    ini.pop();
    if ini.last() != Some(&u16::from(b'\\')) {
        ini.push(u16::from(b'\\'));
    }
    ini.extend("desktop.ini\0".encode_utf16());
    let file = PCWSTR(ini.as_ptr());
    let names_class = || {
        [w!("CLSID"), w!("CLSID2")].into_iter().any(|key| {
            let mut value = [0u16; 4];
            // SAFETY: NUL-terminated names and path, alive for the call; a writable buffer whose length is passed.
            let n = unsafe { GetPrivateProfileStringW(w!(".ShellClassInfo"), key, w!(""), Some(&mut value), file) };
            n > 0
        })
    };
    junction_from(attrs_at(&raw), || attrs_at(&ini), names_class)
}

/// The rule of folder_is_junction with its facts injected. A folder whose attributes cannot be read (None), a file, and
/// a folder that is a reparse point (a junction or a symbolic link), offline or dehydrated count as a junction, and
/// nothing inside them is looked at; a folder that is neither read-only nor system does not, and its desktop.ini is not
/// looked at. Else no desktop.ini (None) is no junction; a desktop.ini that is a link, a folder, offline or dehydrated
/// counts as one and is never read (opening it would follow the link to a remote file or download it); only a plain
/// file is read, through `names_class`.
pub fn junction_from(
    dir_attrs: Option<u32>,
    ini_attrs: impl FnOnce() -> Option<u32>,
    names_class: impl FnOnce() -> bool,
) -> bool {
    const READONLY_OR_SYSTEM: u32 = 0x1 | 0x4;
    const DIRECTORY: u32 = 0x10;
    const LINK_OR_REMOTE: u32 = 0x400 | 0x1000 | 0x4_0000 | 0x40_0000;
    let Some(dir) = dir_attrs.filter(|a| a & DIRECTORY != 0 && a & LINK_OR_REMOTE == 0) else { return true };
    if dir & READONLY_OR_SYSTEM == 0 {
        return false;
    }
    match ini_attrs() {
        None => false,
        Some(a) if !attrs_allow_icon(a) || a & DIRECTORY != 0 => true,
        Some(_) => names_class(),
    }
}

/// GetFileAttributesW of a NUL-terminated path (it does not follow the last component), None when it fails.
fn attrs_at(raw: &[u16]) -> Option<u32> {
    // SAFETY: a NUL-terminated path, alive for the call.
    let attrs = unsafe { GetFileAttributesW(PCWSTR(raw.as_ptr())) };
    (attrs != INVALID_FILE_ATTRIBUTES).then_some(attrs)
}

/// GetFileAttributesW of the item itself (it does not follow a link), None when it fails.
fn file_attrs(p: &WidePath) -> Option<u32> {
    let name = HSTRING::from(p.to_string_lossy());
    // SAFETY: a NUL-terminated path.
    let attrs = unsafe { GetFileAttributesW(&name) };
    (attrs != INVALID_FILE_ATTRIBUTES).then_some(attrs)
}

/// Icons (thumbs None) or thumbnails (Some(cache_only)) of the items, then ReqDone.
pub fn run(req: ReqId, gen: Gen, items: &[ItemRef], px: u16, thumbs: Option<bool>, w: &Writer, cfg: &HostCfg) {
    let is_thumb = thumbs.is_some();
    let kind = if is_thumb { CallKind::Thumb } else { CallKind::Icon };
    // The items of a request share their folders: each folder is judged, and its long form read, once.
    let junctions = RefCell::new(HashMap::<WidePath, bool>::new());
    let is_junction = |d: &WidePath| *junctions.borrow_mut().entry(d.clone()).or_insert_with(|| folder_is_junction(d));
    let longs = RefCell::new(HashMap::<WidePath, Option<WidePath>>::new());
    let long_of = |d: &WidePath| longs.borrow_mut().entry(d.clone()).or_insert_with(|| gate::long_path(d)).clone();
    let is_link = |p: &WidePath| !is_thumb && ext_whole(p) == LINK_EXT;
    let check = |p: &WidePath| {
        if is_thumb {
            allowed_with(p, true, drive_kind, file_attrs, is_junction, long_of)
        } else {
            icon_allowed_with(p, drive_kind, file_attrs, is_junction, long_of)
        }
    };
    let source_ok =
        |q: &WidePath| allowed_kind_with(q, &LINK_ICON_SOURCES, drive_kind, file_attrs, is_junction, long_of);
    run_with(req, gen, items, is_thumb, &|e| w.send(e), &check, &mut |p, ext| {
        let _g = crumbs::enter(kind, ext);
        if is_link(p) {
            link_icon_with(p, read_link, expand_vars, source_ok, |q, index| extract_icon(q, index, px))
        } else {
            image_of(p, px, thumbs, cfg)
        }
    });
}

/// The loop of `run` with its three seams: where events go, the check, and the load. The check runs for every item
/// before the load; an item it refuses is never loaded, and ReqDone is sent in any case.
pub fn run_with(
    req: ReqId,
    gen: Gen,
    items: &[ItemRef],
    is_thumb: bool,
    send: &dyn Fn(&ShellEvt),
    check: &dyn Fn(&WidePath) -> bool,
    load: &mut dyn FnMut(&WidePath, &str) -> Option<Bgra>,
) {
    for (index, item) in items.iter().enumerate() {
        if host::cancelled(gen) {
            break;
        }
        let ItemRef::Path(p) = item else { continue };
        if !check(p) {
            continue;
        }
        let ext = crumbs::ext_of(p);
        let img = load(p, &ext);
        let Some(b) = img else { continue };
        let (Ok(bw), Ok(bh)) = (u16::try_from(b.w), u16::try_from(b.h)) else { continue };
        if bw == 0 || bh == 0 || bw > MAX_PIXELS_SIDE || bh > MAX_PIXELS_SIDE {
            continue;
        }
        let pixels = Pixels { w: bw, h: bh, bgra: gdi::to_bytes(&b) };
        let index = index as u32;
        send(&if is_thumb {
            ShellEvt::Thumb { req, gen, index, px: pixels }
        } else {
            ShellEvt::Icon { req, gen, index, px: pixels }
        });
    }
    send(&ShellEvt::ReqDone { req });
}

/// The image of one item, or None (no image, a failure).
fn image_of(p: &WidePath, px: u16, thumbs: Option<bool>, cfg: &HostCfg) -> Option<Bgra> {
    let point = if thumbs.is_some() { "thumb" } else { "icon" };
    if let (Some(dll), Some(true)) = (&cfg.fault_dll, cfg.fault_point.as_deref().map(|f| f == point)) {
        return if thumbs.is_some() { fault_thumb(dll, p, px) } else { fault_icon(dll, px) };
    }
    let name = HSTRING::from(p.to_string_lossy());
    // SAFETY: a NUL-terminated path; no bind context.
    let factory: IShellItemImageFactory = unsafe { SHCreateItemFromParsingName(&name, None::<&IBindCtx>) }.ok()?;
    let flags = match thumbs {
        None => SIIGBF_ICONONLY,
        Some(false) => SIIGBF_THUMBNAILONLY,
        Some(true) => SIIGBF(SIIGBF_THUMBNAILONLY.0 | SIIGBF_INCACHEONLY.0),
    };
    let side = i32::from(px);
    // SAFETY: a valid factory; the bitmap returned is owned here and deleted below.
    let bmp = unsafe { factory.GetImage(SIZE { cx: side, cy: side }, flags) }.ok()?;
    bitmap(bmp)
}

/// A link file's facts: the file is opened once and judged on its handle (Pinned, a kind of LINK_EXT), its bytes are
/// read through that handle and parsed (lnk::parse_link). No shell link object is created, so the link's item-ID list
/// is never bound to the namespace and nothing it names is resolved or reached. An advertised (installer) shortcut is
/// not read: its icon belongs to the installer.
pub fn read_link(p: &WidePath) -> Option<LinkFacts> {
    let file = Pinned::open(p, &[LINK_EXT], drive_kind)?;
    let parts = lnk::parse_link(&file.read_all(lnk::MAX_LINK_BYTES)?)?;
    Some(link_facts(parts, decode_ansi))
}

/// LinkParts as LinkFacts, ANSI text through `decode` (text it cannot decode counts as absent).
pub fn link_facts(parts: LinkParts, decode: impl Fn(&[u8]) -> Option<Vec<u16>>) -> LinkFacts {
    let text = |t: Option<LinkText>| match t {
        Some(LinkText::Wide(w)) => w,
        Some(LinkText::Ansi(a)) => decode(&a).unwrap_or_default(),
        None => Vec::new(),
    };
    LinkFacts { icon: text(parts.icon), index: parts.index, target: text(parts.target) }
}

/// Bytes of the system's ANSI code page as UTF-16; None when they do not decode.
fn decode_ansi(bytes: &[u8]) -> Option<Vec<u16>> {
    if bytes.is_empty() {
        return Some(Vec::new());
    }
    // SAFETY: a readable byte slice whose length is passed; no output buffer (the length is counted).
    let n = unsafe { MultiByteToWideChar(CP_ACP, MB_ERR_INVALID_CHARS, bytes, None) };
    let mut out = vec![0u16; usize::try_from(n).ok().filter(|&n| n > 0)?];
    // SAFETY: the same bytes and a writable buffer of the counted length.
    let got = unsafe { MultiByteToWideChar(CP_ACP, MB_ERR_INVALID_CHARS, bytes, Some(&mut out)) };
    (usize::try_from(got).ok() == Some(out.len())).then_some(out)
}

/// ExpandEnvironmentStringsW (the host's own environment: no file is touched); the text unchanged on failure.
fn expand_vars(s: &[u16]) -> Vec<u16> {
    let mut src = s.to_vec();
    src.push(0);
    let mut out = vec![0u16; 1024];
    // SAFETY: a NUL-terminated source and a writable buffer whose length is passed.
    let n = unsafe { ExpandEnvironmentStringsW(PCWSTR(src.as_ptr()), Some(&mut out)) } as usize;
    if n == 0 || n > out.len() {
        return s.to_vec();
    }
    out.truncate(n.saturating_sub(1));
    out
}

/// The icon at `index` of a local resource file or icon file, at `px`: the file is opened once and judged on its
/// handle (Pinned, a kind of LINK_ICON_SOURCES), its icon image is read through that handle as data (iconres: the
/// file is never loaded and never reopened by name) and handed to user32 as data. A system file whose icons Windows
/// keeps in its resource file (mun_for) is read from that file, pinned the same way and only at that exact path.
pub fn extract_icon(p: &WidePath, index: i32, px: u16) -> Option<Bgra> {
    let file = Pinned::open(p, &LINK_ICON_SOURCES, drive_kind)?;
    let mut image = iconres::icon_image(&file, index, px);
    if image.is_none() && !iconres::has_icon_groups(&file) {
        let mun = windows_dir().and_then(|w| mun_for(file.path(), &w))?;
        let res = Pinned::open(&mun, &["mun"], drive_kind).filter(|r| same_path(r.path(), &mun))?;
        image = iconres::icon_image(&res, index, px);
    }
    icon_from_image(&image?, px)
}

/// Where Windows keeps the resources of a file of its own folders: `<windows>\SystemResources\<name>.mun` for a file
/// directly in `<windows>\System32` or `<windows>\SysWOW64`, `windows` being the system's Windows folder. None for
/// any other file.
pub fn mun_for(file: &WidePath, windows: &WidePath) -> Option<WidePath> {
    let dir = file.parent()?;
    let system = ["System32", "SysWOW64"].iter().any(|d| {
        let units: Vec<u16> = d.encode_utf16().collect();
        windows.join(&units).is_ok_and(|s| same_path(&s, &dir))
    });
    if !system {
        return None;
    }
    let mut name = file.file_name()?.to_vec();
    name.extend(".mun".encode_utf16());
    let folder: Vec<u16> = "SystemResources".encode_utf16().collect();
    windows.join(&folder).ok()?.join(&name).ok()
}

/// Two paths are the same text, ASCII letters compared without case (no other folding: a difference refuses).
fn same_path(a: &WidePath, b: &WidePath) -> bool {
    let fold = |u: u16| if (u16::from(b'a')..=u16::from(b'z')).contains(&u) { u - 32 } else { u };
    a.units().len() == b.units().len() && a.units().iter().zip(b.units()).all(|(&x, &y)| fold(x) == fold(y))
}

/// The system's Windows folder (GetSystemWindowsDirectoryW), never the environment's.
fn windows_dir() -> Option<WidePath> {
    let mut buf = [0u16; 260];
    // SAFETY: a writable buffer whose length is passed.
    let n = unsafe { GetSystemWindowsDirectoryW(Some(&mut buf)) } as usize;
    WidePath::new(buf.get(..n).filter(|s| !s.is_empty())?).ok()
}

/// One icon image (iconres::image_ok passed) as an icon of `px` pixels: CreateIconFromResourceEx reads the bytes as
/// data.
fn icon_from_image(image: &[u8], px: u16) -> Option<Bgra> {
    let side = i32::from(px);
    // SAFETY: a readable buffer whose length is passed; the icon made is owned here and destroyed below.
    let icon = unsafe { CreateIconFromResourceEx(image, true, 0x0003_0000, side, side, LR_DEFAULTCOLOR) }.ok()?;
    let b = gdi::hicon_to_bgra(icon);
    // SAFETY: the icon made above, destroyed once.
    let _ = unsafe { DestroyIcon(icon) };
    b
}

/// Reads and deletes a bitmap.
fn bitmap(bmp: HBITMAP) -> Option<Bgra> {
    let b = gdi::hbitmap_to_bgra(bmp);
    // SAFETY: a bitmap this module owns, deleted once.
    let _ = unsafe { DeleteObject(HGDIOBJ(bmp.0)) };
    b
}

/// FaultIcon::GetIconLocation and Extract (debug builds, registration-free).
fn fault_icon(dll: &std::path::Path, px: u16) -> Option<Bgra> {
    let x: IExtractIconW = fault::create(dll, &fault::CLSID_FAULT_ICON).ok()?;
    let mut file = [0u16; 260];
    let (mut index, mut flags) = (0i32, 0u32);
    // SAFETY: a writable buffer of 260 units and two writable out values.
    unsafe { x.GetIconLocation(0, &mut file, &mut index, &mut flags) }.ok()?;
    let mut large = HICON::default();
    // SAFETY: the location the handler just gave; one out icon, owned and destroyed below.
    unsafe { x.Extract(windows::core::PCWSTR(file.as_ptr()), index as u32, Some(&mut large), None, u32::from(px)) }
        .ok()?;
    let b = gdi::hicon_to_bgra(large);
    // SAFETY: the icon Extract made for this call, destroyed once.
    let _ = unsafe { DestroyIcon(large) };
    b
}

/// FaultThumb: IInitializeWithItem then IThumbnailProvider::GetThumbnail (debug builds, registration-free).
fn fault_thumb(dll: &std::path::Path, p: &WidePath, px: u16) -> Option<Bgra> {
    let name = HSTRING::from(p.to_string_lossy());
    // SAFETY: a NUL-terminated path; no bind context.
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(&name, None::<&IBindCtx>) }.ok()?;
    let init: IInitializeWithItem = fault::create(dll, &fault::CLSID_FAULT_THUMB).ok()?;
    // SAFETY: a valid item, read access.
    unsafe { init.Initialize(&item, STGM_READ.0) }.ok()?;
    let thumb: IThumbnailProvider = init.cast().ok()?;
    let (mut bmp, mut alpha) = (HBITMAP::default(), WTS_ALPHATYPE::default());
    // SAFETY: two writable out values; the bitmap is owned and deleted by bitmap().
    unsafe { thumb.GetThumbnail(u32::from(px), &mut bmp, &mut alpha) }.ok()?;
    bitmap(bmp)
}

#[cfg(test)]
mod tests {
    use super::iconres::tests::{dib, ico, sample};
    use super::lnk::tests::{info, string, Link};
    use super::lnk::{HAS_ICON_LOCATION, IS_UNICODE};
    use super::*;
    use crate::testkit::TempRoot;

    fn wide(p: &std::path::Path) -> WidePath {
        WidePath::parse(&p.to_string_lossy()).expect("a temp path")
    }

    /// The host's own seams on real files: the check by name, then the pinned reads.
    fn icon_of_link(lnk: &WidePath) -> Option<Bgra> {
        let source_ok = |q: &WidePath| {
            allowed_kind_with(q, &LINK_ICON_SOURCES, drive_kind, file_attrs, folder_is_junction, gate::long_path)
        };
        link_icon_with(lnk, read_link, expand_vars, source_ok, |q, i| extract_icon(q, i, 32))
    }

    /// A link whose LinkInfo names `dir` + `name`.
    fn link_to(dir: &str, name: &str) -> Vec<u8> {
        let mut l = Link::new();
        l.info = Some(info(dir, name, true));
        l.bytes()
    }

    #[test]
    fn a_shortcut_icon_is_read_from_its_local_target_as_data() {
        let root = TempRoot::new("link-icon");
        let art = root.file("art.ico", &ico(&[(16, 32, dib(16, 0xFF10_2030)), (32, 32, dib(32, 0xFF20_40C0))]));
        let dir = format!("{}\\", root.path().display());
        let lnk = wide(&root.file("a.lnk", &link_to(&dir, "art.ico")));
        let facts = read_link(&lnk).expect("read");
        assert_eq!(String::from_utf16_lossy(&facts.target), art.display().to_string());
        let b = icon_of_link(&lnk).expect("an icon");
        assert_eq!((b.w, b.h), (32, 32));
        assert_eq!(b.px.first(), Some(&0xFF20_40C0), "the 32-pixel image");
        // A program's icon group, from its resources.
        root.file("app.exe", &sample(false));
        let app = wide(&root.file("app.lnk", &link_to(&dir, "app.exe")));
        assert_eq!(icon_of_link(&app).and_then(|b| b.px.first().copied()), Some(0xFF00_0002));
        // An icon location in ANSI text, decoded in the system code page.
        let mut l = Link::new();
        l.strings = vec![(HAS_ICON_LOCATION, string(&art.display().to_string(), false))];
        let named = wide(&root.file("named.lnk", &l.bytes()));
        assert_eq!(icon_of_link(&named).and_then(|b| b.px.first().copied()), Some(0xFF20_40C0));
    }

    /// A link that names its target only through an item-ID list, a link held open by a writer, a target that is a
    /// folder link and a target of another kind all get no icon (the UI keeps the generic shortcut art).
    #[test]
    fn unknown_or_unsafe_targets_get_no_icon() {
        let root = TempRoot::new("link-none");
        let dir = format!("{}\\", root.path().display());
        root.file("art.ico", &ico(&[(32, 32, dib(32, 0xFF20_40C0))]));
        let mut l = Link::new();
        l.flags = IS_UNICODE;
        l.id_list = Some(vec![0x14, 0, 0x1F, 0x50, 0xE0, 0x4F, 0xD0, 0x20, 0xEA, 0x3A, 0x69, 0x10, 0xA2, 0xD8]);
        let ids = wide(&root.file("ids.lnk", &l.bytes()));
        assert_eq!(read_link(&ids), Some(LinkFacts::default()), "nothing learned from the ID list");
        assert!(icon_of_link(&ids).is_none());
        let held = wide(&root.file("held.lnk", &link_to(&dir, "art.ico")));
        let writer = pinned::tests::try_writer(&root.at("held.lnk")).expect("a writer");
        assert!(read_link(&held).is_none(), "a link open for writing is not read");
        drop(writer);
        assert!(icon_of_link(&held).is_some());
        let target = root.dir("target");
        root.junction("joined.ico", &target);
        let joined = wide(&root.file("joined.lnk", &link_to(&dir, "joined.ico")));
        assert!(icon_of_link(&joined).is_none(), "a link as the source");
        root.file("notes.txt", b"text");
        let notes = wide(&root.file("notes.lnk", &link_to(&dir, "notes.txt")));
        assert!(icon_of_link(&notes).is_none(), "a document target");
        root.file("broken.ico", &[0, 0, 1, 0, 1, 0, 32, 32, 0, 0, 1, 0, 32, 0, 0xFF, 0xFF, 0, 0, 22, 0, 0, 0]);
        let broken = wide(&root.file("broken.lnk", &link_to(&dir, "broken.ico")));
        assert!(icon_of_link(&broken).is_none(), "an icon file whose image runs past its end");
    }

    #[test]
    fn link_facts_decode_ansi_text_or_drop_it() {
        let parts = LinkParts {
            icon: Some(LinkText::Ansi(b"C:\\a.ico".to_vec())),
            index: 4,
            target: Some(LinkText::Wide("C:\\b.exe".encode_utf16().collect())),
        };
        let ascii = |b: &[u8]| b.is_ascii().then(|| b.iter().map(|&c| u16::from(c)).collect());
        let facts = link_facts(parts.clone(), ascii);
        assert_eq!(facts.icon, "C:\\a.ico".encode_utf16().collect::<Vec<u16>>());
        assert_eq!((facts.index, facts.target.len()), (4, 8));
        let facts = link_facts(parts, |_| None);
        assert!(facts.icon.is_empty(), "text that does not decode is absent");
        assert_eq!(decode_ansi(b"C:\\made-up\\a.ico"), Some("C:\\made-up\\a.ico".encode_utf16().collect()));
        assert_eq!(decode_ansi(b""), Some(Vec::new()));
    }

    #[test]
    fn system_files_read_their_icons_from_the_resource_folder() {
        let p = |s: &str| WidePath::parse(s).expect("a path");
        let win = p(r"C:\Windows");
        let mun = |s: &str| mun_for(&p(s), &win).map(|m| m.to_string_lossy());
        let want = Some(r"C:\Windows\SystemResources\shell32.dll.mun".to_string());
        assert_eq!(mun(r"C:\Windows\System32\shell32.dll"), want);
        assert_eq!(mun(r"c:\windows\system32\shell32.dll"), Some(r"C:\Windows\SystemResources\shell32.dll.mun".into()));
        assert_eq!(mun(r"C:\Windows\SysWOW64\a.exe"), Some(r"C:\Windows\SystemResources\a.exe.mun".into()));
        for other in [r"C:\Windows\System32\sub\a.dll", r"C:\Windows\a.exe", r"C:\made-up\System32\a.dll"] {
            assert_eq!(mun(other), None, "{other}");
        }
        assert!(same_path(&p(r"C:\A\b.dll"), &p(r"c:\a\B.DLL")));
        assert!(!same_path(&p(r"C:\A\b.dll"), &p(r"C:\A\b.dl")));
        assert!(!same_path(&p("C:\\\u{c0}"), &p("C:\\\u{e0}")), "only ASCII letters fold");
    }
}
