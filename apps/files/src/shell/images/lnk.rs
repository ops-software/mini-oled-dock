//! The shortcut reader of the shell host: a link file (MS-SHLLINK) read from its bytes alone, every size and offset
//! checked against them, so the shell's link object is never created. That object's path query binds a link's item-ID
//! list to the shell namespace, which can load the namespace extension the file names: this reader skips the ID list
//! unread. It takes the header's flags and icon index, the LinkInfo's local base path and common path suffix, the
//! StringData's icon location and the ExtraData's two environment blocks. A link with the wrong header, an installer
//! (Darwin) id, or any size or offset out of its bytes gives nothing; a link whose target is known only through its
//! ID list (or only on a network share) has no target.

/// The most bytes of a link file the host reads; a larger file is refused unread.
pub const MAX_LINK_BYTES: u64 = 1 << 20;

/// Text as a link stores it: UTF-16 units, or bytes of the system's ANSI code page (the host decodes them).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkText {
    Wide(Vec<u16>),
    Ansi(Vec<u8>),
}

/// What a link says about its icon: the icon location (the icon block's expandable one first, then the StringData's),
/// the header's icon index, and the target (the environment block's expandable path first, then the LinkInfo's local
/// path). None where the link names nothing that can be learned without the namespace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkParts {
    pub icon: Option<LinkText>,
    pub index: i32,
    pub target: Option<LinkText>,
}

const HEADER_SIZE: usize = 0x4C;
/// CLSID 00021401-0000-0000-C000-000000000046 as the header stores it.
const LINK_CLSID: [u8; 16] = [0x01, 0x14, 0x02, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

pub(crate) const HAS_ID_LIST: u32 = 0x1;
pub(crate) const HAS_LINK_INFO: u32 = 0x2;
pub(crate) const HAS_NAME: u32 = 0x4;
pub(crate) const HAS_RELATIVE_PATH: u32 = 0x8;
pub(crate) const HAS_WORKING_DIR: u32 = 0x10;
pub(crate) const HAS_ARGUMENTS: u32 = 0x20;
pub(crate) const HAS_ICON_LOCATION: u32 = 0x40;
pub(crate) const IS_UNICODE: u32 = 0x80;
pub(crate) const FORCE_NO_LINK_INFO: u32 = 0x100;
pub(crate) const HAS_EXP_STRING: u32 = 0x200;
pub(crate) const HAS_DARWIN_ID: u32 = 0x1000;
pub(crate) const HAS_EXP_ICON: u32 = 0x4000;

pub(crate) const ENV_BLOCK: u32 = 0xA000_0001;
pub(crate) const DARWIN_BLOCK: u32 = 0xA000_0006;
pub(crate) const ICON_ENV_BLOCK: u32 = 0xA000_0007;
/// The size of both environment blocks: size and signature, 260 ANSI bytes, 260 UTF-16 units.
pub(crate) const ENV_BLOCK_SIZE: usize = 0x314;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    b.get(at..at.checked_add(2)?)?.try_into().ok().map(u16::from_le_bytes)
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at.checked_add(4)?)?.try_into().ok().map(u32::from_le_bytes)
}

fn usize_at(b: &[u8], at: usize) -> Option<usize> {
    u32_at(b, at).and_then(|v| usize::try_from(v).ok())
}

/// The bytes from `at` to the first NUL, which must lie inside `b`.
fn ansi_z(b: &[u8], at: usize) -> Option<&[u8]> {
    let tail = b.get(at..)?;
    tail.get(..tail.iter().position(|&c| c == 0)?)
}

/// The UTF-16 units from `at` to the first NUL unit, which must lie inside `b`.
fn wide_z(b: &[u8], at: usize) -> Option<Vec<u16>> {
    let units: Vec<u16> = b.get(at..)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let n = units.iter().position(|&u| u == 0)?;
    Some(units[..n].to_vec())
}

/// A StringData string or a block's field, cut at its first NUL: Wide for UTF-16 bytes, else Ansi.
fn text_of(raw: &[u8], unicode: bool) -> LinkText {
    if unicode {
        let units = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]));
        LinkText::Wide(units.take_while(|&u| u != 0).collect())
    } else {
        LinkText::Ansi(raw.iter().copied().take_while(|&c| c != 0).collect())
    }
}

/// None for an empty text.
fn non_empty(t: LinkText) -> Option<LinkText> {
    let empty = match &t {
        LinkText::Wide(w) => w.is_empty(),
        LinkText::Ansi(a) => a.is_empty(),
    };
    (!empty).then_some(t)
}

/// The local path of a LinkInfo (its base path and common path suffix, UTF-16 when the header carries the Unicode
/// offsets): Some(None) when it names no local path (only a share), None when a size or offset breaks a bound.
fn local_path(info: &[u8]) -> Option<Option<LinkText>> {
    const VOLUME_ID_AND_LOCAL_BASE_PATH: u32 = 0x1;
    let header = usize_at(info, 4)?;
    if !(0x1C..=info.len()).contains(&header) {
        return None;
    }
    if u32_at(info, 8)? & VOLUME_ID_AND_LOCAL_BASE_PATH == 0 {
        return Some(None);
    }
    // Every string starts after the header, and every one the header declares is checked, used or not.
    let at = |field: usize| usize_at(info, field).filter(|&o| o >= header);
    let mut path = ansi_z(info, at(16)?)?.to_vec();
    path.extend_from_slice(ansi_z(info, at(24)?)?);
    if header >= 0x24 && (usize_at(info, 28)? != 0 || usize_at(info, 32)? != 0) {
        let mut wide = wide_z(info, at(28)?)?;
        wide.extend(wide_z(info, at(32)?)?);
        return Some(non_empty(LinkText::Wide(wide)));
    }
    Some(non_empty(LinkText::Ansi(path)))
}

/// The path of an environment block (its UTF-16 field first, then its ANSI one): Some(None) when both are empty, None
/// when the block has the wrong size or a field has no NUL.
fn env_path(block: &[u8]) -> Option<Option<LinkText>> {
    if block.len() != ENV_BLOCK_SIZE {
        return None;
    }
    let wide = wide_z(block.get(268..)?, 0)?;
    if !wide.is_empty() {
        return Some(Some(LinkText::Wide(wide)));
    }
    Some(non_empty(LinkText::Ansi(ansi_z(block.get(8..268)?, 0)?.to_vec())))
}

/// A link file's icon facts, read from its bytes only (see the module text). None for anything that is not a well
/// formed shell link, and for an advertised (installer) shortcut, whose icon belongs to the installer.
pub fn parse_link(b: &[u8]) -> Option<LinkParts> {
    if usize_at(b, 0)? != HEADER_SIZE || b.get(4..20)? != LINK_CLSID || b.len() < HEADER_SIZE {
        return None;
    }
    let flags = u32_at(b, 20)?;
    if flags & HAS_DARWIN_ID != 0 {
        return None;
    }
    let index = i32::from_le_bytes(b.get(56..60)?.try_into().ok()?);
    let mut at = HEADER_SIZE;
    if flags & HAS_ID_LIST != 0 {
        // Skipped unread: its size, then that many bytes.
        at = at.checked_add(2)?.checked_add(usize::from(u16_at(b, at)?))?;
        if at > b.len() {
            return None;
        }
    }
    let mut local = None;
    if flags & HAS_LINK_INFO != 0 {
        let end = at.checked_add(usize_at(b, at)?)?;
        let info = b.get(at..end)?;
        let path = local_path(info)?;
        if flags & FORCE_NO_LINK_INFO == 0 {
            local = path;
        }
        at = end;
    }
    let unicode = flags & IS_UNICODE != 0;
    let mut icon_location = None;
    for bit in [HAS_NAME, HAS_RELATIVE_PATH, HAS_WORKING_DIR, HAS_ARGUMENTS, HAS_ICON_LOCATION] {
        if flags & bit == 0 {
            continue;
        }
        let units = usize::from(u16_at(b, at)?);
        let start = at.checked_add(2)?;
        let end = start.checked_add(if unicode { units.checked_mul(2)? } else { units })?;
        let raw = b.get(start..end)?;
        if bit == HAS_ICON_LOCATION {
            icon_location = non_empty(text_of(raw, unicode));
        }
        at = end;
    }
    let (mut env, mut icon_env) = (None, None);
    // The ExtraData blocks, up to the terminal block (a size under 4) or the end of the file.
    while let Some(size) = usize_at(b, at) {
        if size < 4 {
            break;
        }
        let end = at.checked_add(size)?;
        let block = b.get(at..end)?;
        match u32_at(block, 4)? {
            ENV_BLOCK => env = env_path(block)?,
            ICON_ENV_BLOCK => icon_env = env_path(block)?,
            DARWIN_BLOCK => return None,
            _ => {}
        }
        at = end;
    }
    let icon = icon_env.filter(|_| flags & HAS_EXP_ICON != 0).or(icon_location);
    let target = env.filter(|_| flags & HAS_EXP_STRING != 0).or(local);
    Some(LinkParts { icon, index, target })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A link file built field by field, for the parser's tests.
    #[derive(Clone, Default)]
    pub(crate) struct Link {
        pub(crate) flags: u32,
        pub(crate) index: i32,
        pub(crate) id_list: Option<Vec<u8>>,
        pub(crate) info: Option<Vec<u8>>,
        pub(crate) strings: Vec<(u32, Vec<u8>)>,
        pub(crate) extra: Vec<Vec<u8>>,
        pub(crate) terminal: bool,
    }

    impl Link {
        pub(crate) fn new() -> Link {
            Link { terminal: true, ..Link::default() }
        }

        pub(crate) fn bytes(&self) -> Vec<u8> {
            let mut flags = self.flags;
            let mut b = Vec::new();
            b.extend_from_slice(&(HEADER_SIZE as u32).to_le_bytes());
            b.extend_from_slice(&LINK_CLSID);
            if self.id_list.is_some() {
                flags |= HAS_ID_LIST;
            }
            if self.info.is_some() {
                flags |= HAS_LINK_INFO;
            }
            for (bit, _) in &self.strings {
                flags |= bit;
            }
            b.extend_from_slice(&flags.to_le_bytes());
            b.resize(56, 0);
            b.extend_from_slice(&self.index.to_le_bytes());
            b.resize(HEADER_SIZE, 0);
            if let Some(ids) = &self.id_list {
                b.extend_from_slice(&(ids.len() as u16).to_le_bytes());
                b.extend_from_slice(ids);
            }
            if let Some(info) = &self.info {
                b.extend_from_slice(info);
            }
            let mut strings = self.strings.clone();
            strings.sort_by_key(|(bit, _)| *bit);
            for (_, s) in &strings {
                b.extend_from_slice(s);
            }
            for block in &self.extra {
                b.extend_from_slice(block);
            }
            if self.terminal {
                b.extend_from_slice(&0u32.to_le_bytes());
            }
            b
        }
    }

    fn utf16(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn wide_bytes(s: &str) -> Vec<u8> {
        utf16(s).iter().flat_map(|u| u.to_le_bytes()).collect()
    }

    /// A StringData string: its count, then its characters.
    pub(crate) fn string(s: &str, unicode: bool) -> Vec<u8> {
        let (count, body) = if unicode { (utf16(s).len(), wide_bytes(s)) } else { (s.len(), s.as_bytes().to_vec()) };
        let mut b = (count as u16).to_le_bytes().to_vec();
        b.extend(body);
        b
    }

    /// A LinkInfo with a local base path and suffix (ANSI), and their UTF-16 copies when `wide`.
    pub(crate) fn info(base: &str, suffix: &str, wide: bool) -> Vec<u8> {
        let header: u32 = if wide { 0x24 } else { 0x1C };
        // A VolumeID of a fixed drive with an empty label, never read by the parser.
        let mut tail = [17u32.to_le_bytes(), 3u32.to_le_bytes(), 0u32.to_le_bytes(), 16u32.to_le_bytes()].concat();
        tail.push(0);
        let base_at = header as usize + tail.len();
        tail.extend_from_slice(base.as_bytes());
        tail.push(0);
        let suffix_at = header as usize + tail.len();
        tail.extend_from_slice(suffix.as_bytes());
        tail.push(0);
        let (mut wbase_at, mut wsuffix_at) = (0, 0);
        if wide {
            wbase_at = header as usize + tail.len();
            tail.extend(wide_bytes(base));
            tail.extend([0, 0]);
            wsuffix_at = header as usize + tail.len();
            tail.extend(wide_bytes(suffix));
            tail.extend([0, 0]);
        }
        let size = header as usize + tail.len();
        let mut b = Vec::new();
        for v in [size, header as usize, 1, header as usize, base_at, 0, suffix_at] {
            b.extend_from_slice(&(v as u32).to_le_bytes());
        }
        if wide {
            b.extend_from_slice(&(wbase_at as u32).to_le_bytes());
            b.extend_from_slice(&(wsuffix_at as u32).to_le_bytes());
        }
        b.extend(tail);
        b
    }

    /// An environment block with `signature`: `ansi` and `wide` in their fields.
    pub(crate) fn env_block(signature: u32, ansi: &str, wide: &str) -> Vec<u8> {
        let mut b = (ENV_BLOCK_SIZE as u32).to_le_bytes().to_vec();
        b.extend_from_slice(&signature.to_le_bytes());
        let mut a = ansi.as_bytes().to_vec();
        a.resize(260, 0);
        b.extend(a);
        let mut w = wide_bytes(wide);
        w.resize(520, 0);
        b.extend(w);
        b
    }

    fn wide(s: &str) -> Option<LinkText> {
        Some(LinkText::Wide(utf16(s)))
    }

    fn ansi(s: &str) -> Option<LinkText> {
        Some(LinkText::Ansi(s.as_bytes().to_vec()))
    }

    #[test]
    fn a_link_with_a_local_path_and_an_icon_location() {
        let mut l = Link::new();
        l.flags = IS_UNICODE;
        l.index = -12;
        l.id_list = Some(vec![0x14, 0, 0x1F, 0x50, 1, 2, 3, 4]);
        l.info = Some(info(r"C:\made-up\", "app.exe", false));
        let icons = string(r"C:\made-up\icons.dll", true);
        l.strings = vec![(HAS_NAME, string("A name", true)), (HAS_ICON_LOCATION, icons)];
        let got = parse_link(&l.bytes()).expect("parsed");
        let want = LinkParts { icon: wide(r"C:\made-up\icons.dll"), index: -12, target: ansi(r"C:\made-up\app.exe") };
        assert_eq!(got, want);
        l.info = Some(info(r"C:\made-up\", "app.exe", true));
        assert_eq!(parse_link(&l.bytes()).and_then(|p| p.target), wide(r"C:\made-up\app.exe"), "the Unicode copy");
        l.flags = 0;
        l.strings = vec![(HAS_ARGUMENTS, string("-x", false)), (HAS_ICON_LOCATION, string(r"C:\a.ico", false))];
        assert_eq!(parse_link(&l.bytes()).and_then(|p| p.icon), ansi(r"C:\a.ico"), "ANSI strings");
    }

    /// A link that knows its target only through its item-ID list has none here: the list is never read.
    #[test]
    fn an_id_list_alone_names_no_target() {
        let mut l = Link::new();
        l.id_list = Some(vec![0x14, 0, 0x1F, 0x50, 0xE0, 0x4F, 0xD0, 0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(parse_link(&l.bytes()), Some(LinkParts::default()));
        // The list's bytes are skipped whatever they hold, a path among them too.
        l.id_list = Some(r"C:\made-up\app.exe".bytes().chain([0]).collect());
        assert_eq!(parse_link(&l.bytes()), Some(LinkParts::default()));
        // A LinkInfo that names only a share gives no target either, nor one that the header says to ignore.
        let mut share = info(r"C:\made-up\", "app.exe", false);
        share[8] = 2;
        l.info = Some(share);
        assert_eq!(parse_link(&l.bytes()).and_then(|p| p.target), None);
        l.info = Some(info(r"C:\made-up\", "app.exe", false));
        l.flags = FORCE_NO_LINK_INFO;
        assert_eq!(parse_link(&l.bytes()).and_then(|p| p.target), None);
    }

    #[test]
    fn the_environment_blocks_come_first() {
        let mut l = Link::new();
        l.flags = HAS_EXP_STRING | HAS_EXP_ICON;
        l.info = Some(info(r"C:\made-up\", "app.exe", false));
        l.strings = vec![(HAS_ICON_LOCATION, string(r"C:\made-up\plain.ico", false))];
        l.extra = vec![
            env_block(0xA000_0003, "", ""),
            env_block(ENV_BLOCK, r"%ProgramFiles%\made-up\app.exe", r"%ProgramFiles%\made-up\app.exe"),
            env_block(ICON_ENV_BLOCK, r"%SystemRoot%\made-up.dll", ""),
        ];
        let got = parse_link(&l.bytes()).expect("parsed");
        assert_eq!(got.target, wide(r"%ProgramFiles%\made-up\app.exe"));
        assert_eq!(got.icon, ansi(r"%SystemRoot%\made-up.dll"), "the ANSI field when the UTF-16 one is empty");
        // Without their flags the blocks are not used.
        l.flags = 0;
        let got = parse_link(&l.bytes()).expect("parsed");
        assert_eq!((got.icon, got.target), (ansi(r"C:\made-up\plain.ico"), ansi(r"C:\made-up\app.exe")));
        // A missing terminal block ends the data too.
        l.terminal = false;
        assert!(parse_link(&l.bytes()).is_some());
    }

    #[test]
    fn installer_links_and_foreign_files_give_nothing() {
        let mut l = Link::new();
        l.flags = HAS_DARWIN_ID;
        assert_eq!(parse_link(&l.bytes()), None, "the Darwin flag");
        l.flags = 0;
        l.extra = vec![env_block(DARWIN_BLOCK, "x", "x")];
        assert_eq!(parse_link(&l.bytes()), None, "a Darwin block");
        let good = Link::new().bytes();
        assert!(parse_link(&good).is_some());
        let mut other_class = good.clone();
        other_class[4] ^= 1;
        assert_eq!(parse_link(&other_class), None);
        let mut other_size = good.clone();
        other_size[0] = 0x4D;
        assert_eq!(parse_link(&other_size), None);
        assert_eq!(parse_link(&good[..HEADER_SIZE - 1]), None);
        assert_eq!(parse_link(b"[InternetShortcut]\r\nURL=file:///C:/made-up\r\n"), None);
        assert_eq!(parse_link(&[]), None);
    }

    /// Every size and offset is checked: a field that points past its structure, a string without its NUL, a count past
    /// the end and an environment block of another size each make the whole link unreadable.
    #[test]
    fn broken_bounds_give_nothing() {
        let mut l = Link::new();
        l.info = Some(info(r"C:\made-up\", "app.exe", true));
        l.strings = vec![(HAS_ICON_LOCATION, string(r"C:\made-up\icons.dll", true))];
        l.flags = IS_UNICODE | HAS_EXP_STRING;
        l.extra = vec![env_block(ENV_BLOCK, "a", "a")];
        let good = l.bytes();
        assert!(parse_link(&good).is_some());
        let info_at = HEADER_SIZE;
        let field = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        let cases: Vec<(&str, usize, u32)> = vec![
            ("LinkInfo size past the end", info_at, 0x7FFF_FFFF),
            ("LinkInfo size under its header", info_at, 0x10),
            ("header size past the LinkInfo", info_at + 4, 0x1000),
            ("header size too small", info_at + 4, 0x10),
            ("base path past the LinkInfo", info_at + 16, 0x1000),
            ("base path inside the header", info_at + 16, 4),
            ("suffix past the LinkInfo", info_at + 24, u32::MAX),
            ("Unicode base past the LinkInfo", info_at + 28, 0x1000),
            ("Unicode suffix past the LinkInfo", info_at + 32, 0x1000),
        ];
        for (what, at, v) in cases {
            let mut b = good.clone();
            field(&mut b, at, v);
            assert_eq!(parse_link(&b), None, "{what}");
        }
        // A string with no NUL before the end of the LinkInfo.
        let mut no_nul = info(r"C:\made-up\", "app.exe", false);
        let last = no_nul.len() - 1;
        no_nul[last] = b'x';
        let mut m = Link::new();
        m.info = Some(no_nul);
        assert_eq!(parse_link(&m.bytes()), None, "no NUL");
        // A StringData count past the end.
        let mut m = Link::new();
        m.strings = vec![(HAS_ICON_LOCATION, vec![0xFF, 0x7F, b'C'])];
        m.terminal = false;
        assert_eq!(parse_link(&m.bytes()), None, "a count past the end");
        // An environment block of another size, and one past the end.
        let mut m = Link::new();
        let mut short = env_block(ENV_BLOCK, "a", "a");
        short.truncate(0x100);
        short[..4].copy_from_slice(&0x100u32.to_le_bytes());
        m.extra = vec![short];
        assert_eq!(parse_link(&m.bytes()), None, "an environment block of another size");
        let mut m = Link::new();
        m.extra = vec![[0x00, 0x10, 0, 0].to_vec(), ENV_BLOCK.to_le_bytes().to_vec()];
        m.terminal = false;
        assert_eq!(parse_link(&m.bytes()), None, "a block past the end");
        let mut m = Link::new();
        m.extra = vec![6u32.to_le_bytes().to_vec(), vec![0, 0]];
        assert_eq!(parse_link(&m.bytes()), None, "a block too small for its signature");
        // An environment field with no NUL.
        let mut full = env_block(ENV_BLOCK, "", "");
        full[268..788].copy_from_slice(&[b'a', 0].repeat(260));
        let mut m = Link::new();
        m.flags = HAS_EXP_STRING;
        m.extra = vec![full];
        assert_eq!(parse_link(&m.bytes()), None, "a UTF-16 field with no NUL");
        // An ID list that runs past the end.
        let mut b = Link::new().bytes();
        b[20] |= HAS_ID_LIST as u8;
        b.truncate(HEADER_SIZE);
        b.extend_from_slice(&[0x40, 0, 1, 2]);
        assert_eq!(parse_link(&b), None, "an ID list past the end");
    }

    /// xorshift64*: a fixed sequence, so a failure repeats.
    fn rng(seed: &mut u64) -> u64 {
        *seed ^= *seed >> 12;
        *seed ^= *seed << 25;
        *seed ^= *seed >> 27;
        seed.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Malformed links: every cut of a full link, and many with random bytes overwritten by random or extreme values.
    /// None of them panics, and whatever is read stays inside the file.
    #[test]
    fn malformed_links_never_panic() {
        let mut l = Link::new();
        l.flags = IS_UNICODE | HAS_EXP_STRING | HAS_EXP_ICON;
        l.id_list = Some(vec![4, 0, 1, 2]);
        l.info = Some(info(r"C:\made-up\", "app.exe", true));
        l.strings = vec![
            (HAS_NAME, string("n", true)),
            (HAS_RELATIVE_PATH, string(r"..\app.exe", true)),
            (HAS_WORKING_DIR, string(r"C:\made-up", true)),
            (HAS_ARGUMENTS, string("-a", true)),
            (HAS_ICON_LOCATION, string(r"C:\made-up\icons.dll", true)),
        ];
        l.extra = vec![env_block(ENV_BLOCK, "a", "a"), env_block(ICON_ENV_BLOCK, "b", "b")];
        let full = l.bytes();
        assert!(parse_link(&full).is_some());
        let within = |t: &Option<LinkText>| match t {
            Some(LinkText::Wide(w)) => w.len() * 2 <= full.len(),
            Some(LinkText::Ansi(a)) => a.len() <= full.len(),
            None => true,
        };
        for n in 0..full.len() {
            let got = parse_link(&full[..n]);
            assert!(got.as_ref().is_none_or(|p| within(&p.icon) && within(&p.target)), "cut at {n}");
        }
        let extremes = [0u8, 0xFF, 0x7F, 0x80, 0x01, 0x4C];
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        for _ in 0..20_000 {
            let mut b = full.clone();
            for _ in 0..1 + rng(&mut seed) % 6 {
                let at = (rng(&mut seed) % b.len() as u64) as usize;
                let r = rng(&mut seed);
                b[at] =
                    if r.is_multiple_of(2) { extremes[(r >> 8) as usize % extremes.len()] } else { (r >> 16) as u8 };
            }
            if rng(&mut seed).is_multiple_of(4) {
                b.truncate((rng(&mut seed) % b.len() as u64) as usize);
            }
            let got = parse_link(&b);
            assert!(got.as_ref().is_none_or(|p| within(&p.icon) && within(&p.target)));
        }
    }
}
