//! Icons read from a file's bytes as data, for the shell host: the icon resources of a PE file (an exe or a dll, read
//! through its section table and resource directory, never loaded) or the images of an icon file, every size and
//! offset checked against the file. What comes out is the bytes of one icon image (a DIB or a PNG whose header is
//! checked here), which the host hands to user32 as data (CreateIconFromResourceEx). A 16-bit (NE) file, a cursor and
//! anything else give nothing.

use std::cmp::Reverse;

/// Random access to a file's bytes: an open handle in the host, a slice in the tests.
pub trait ReadAt {
    /// The file's size in bytes.
    fn size(&self) -> u64;
    /// Fills `buf` from `off`; false when the file is shorter or the read fails.
    fn read_at(&self, off: u64, buf: &mut [u8]) -> bool;
}

impl ReadAt for [u8] {
    fn size(&self) -> u64 {
        self.len() as u64
    }

    fn read_at(&self, off: u64, buf: &mut [u8]) -> bool {
        let Ok(start) = usize::try_from(off) else { return false };
        match start.checked_add(buf.len()).and_then(|end| self.get(start..end)) {
            Some(s) => {
                buf.copy_from_slice(s);
                true
            }
            None => false,
        }
    }
}

/// The most bytes read for one structure (a directory, an icon group, an icon image): 256 x 256 pixels at 32 bits with
/// their mask are under 300 KiB, a PNG is smaller.
pub const MAX_READ: usize = 4 << 20;

/// RT_ICON and RT_GROUP_ICON.
const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
/// A section table longer than this is not read.
const MAX_SECTIONS: usize = 1024;
/// The high bit of a resource entry: a name string (in the name) or a subdirectory (in the offset).
const HIGH: u32 = 0x8000_0000;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    b.get(at..at.checked_add(2)?)?.try_into().ok().map(u16::from_le_bytes)
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at.checked_add(4)?)?.try_into().ok().map(u32::from_le_bytes)
}

/// `len` bytes from `off`, all inside the file and at most MAX_READ.
fn read<R: ReadAt + ?Sized>(f: &R, off: u64, len: usize) -> Option<Vec<u8>> {
    if len > MAX_READ || off.checked_add(len as u64)? > f.size() {
        return None;
    }
    let mut v = vec![0; len];
    f.read_at(off, &mut v).then_some(v)
}

/// The entry to draw at `px`, of entries given as (side, bits per pixel): the smallest side at least `px`, else the
/// largest; among equal sides the most bits. None for no entry.
pub fn pick(entries: &[(u32, u16)], px: u16) -> Option<usize> {
    let px = u32::from(px);
    let key = |&(side, bits): &(u32, u16)| {
        if side >= px {
            (0, side, Reverse(bits))
        } else {
            (1, u32::MAX - side, Reverse(bits))
        }
    };
    entries.iter().enumerate().min_by_key(|(_, e)| key(e)).map(|(i, _)| i)
}

/// Whether `data` is one icon image user32 can read as data: a PNG whose header names 1 to 1024 pixels a side, or a
/// DIB (a BITMAPINFOHEADER of 1 to 256 pixels a side, uncompressed, 1 to 32 bits) whose colour table, colour rows and
/// mask rows (none needed at 32 bits) all lie inside the data.
pub fn image_ok(data: &[u8]) -> bool {
    const PNG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if data.starts_with(&PNG) {
        let side = |at: usize| data.get(at..at + 4).and_then(|s| s.try_into().ok()).map(u32::from_be_bytes);
        let ihdr = data.get(12..16) == Some(b"IHDR".as_slice());
        let sides_ok = [side(16), side(20)].iter().all(|s| s.is_some_and(|v| (1..=1024).contains(&v)));
        return ihdr && data.len() >= 33 && sides_ok;
    }
    let field = |at: usize| u32_at(data, at).map(u64::from);
    let (Some(40), Some(w), Some(h2), Some(planes), Some(bits), Some(0), Some(used)) =
        (field(0), field(4), field(8), u16_at(data, 12), u16_at(data, 14), field(16), field(32))
    else {
        return false;
    };
    let h = h2 / 2;
    if !(1..=256).contains(&w) || h2 % 2 != 0 || !(1..=256).contains(&h) || planes != 1 {
        return false;
    }
    if ![1, 4, 8, 16, 24, 32].contains(&bits) {
        return false;
    }
    let bits = u64::from(bits);
    let palette = if bits <= 8 && used == 0 { 1 << bits } else { used };
    if palette > 256 || (bits <= 8 && palette > 1 << bits) {
        return false;
    }
    let colour_row = (w * bits).div_ceil(32) * 4;
    let mask_row = w.div_ceil(32) * 4;
    let mask = if bits == 32 { 0 } else { mask_row * h };
    40 + palette * 4 + colour_row * h + mask <= data.len() as u64
}

/// The image data of the icon at `index` drawn at `px`: from a PE file's resources (an index of 0 or more counts the
/// icon groups in their directory's order, names first; a negative one is the group whose id is -index) or from an
/// icon file (index 0 only). None for any other file, an index it does not have, and anything out of bounds.
pub fn icon_image<R: ReadAt + ?Sized>(f: &R, index: i32, px: u16) -> Option<Vec<u8>> {
    let head = read(f, 0, 4)?;
    if head.starts_with(b"MZ") {
        return pe_icon(f, index, px);
    }
    if head == [0, 0, 1, 0] && index == 0 {
        return ico_icon(f, px);
    }
    None
}

/// Whether a PE file has an icon group directory (a system file whose icons Windows keeps in a separate resource file
/// has none).
pub fn has_icon_groups<R: ReadAt + ?Sized>(f: &R) -> bool {
    Pe::read(f).is_some_and(|pe| pe.type_dir(f, RT_GROUP_ICON).is_some())
}

/// An icon file: its directory, the entry for `px`, and that entry's image.
fn ico_icon<R: ReadAt + ?Sized>(f: &R, px: u16) -> Option<Vec<u8>> {
    let count = usize::from(u16_at(&read(f, 0, 6)?, 4)?);
    let dir = read(f, 6, count.checked_mul(16)?)?;
    let entries: Vec<&[u8]> = dir.chunks_exact(16).collect();
    let sides: Vec<(u32, u16)> = entries.iter().map(|e| (side(e[0]), u16_at(e, 6).unwrap_or(0))).collect();
    let e = entries.get(pick(&sides, px)?)?;
    let len = usize::try_from(u32_at(e, 8)?).ok()?;
    let img = read(f, u64::from(u32_at(e, 12)?), len)?;
    image_ok(&img).then_some(img)
}

/// A directory's width or height byte: 0 is 256.
fn side(b: u8) -> u32 {
    if b == 0 {
        256
    } else {
        u32::from(b)
    }
}

/// A PE file's icon group at `index`, its entry for `px`, and that icon's image.
fn pe_icon<R: ReadAt + ?Sized>(f: &R, index: i32, px: u16) -> Option<Vec<u8>> {
    let pe = Pe::read(f)?;
    let groups = pe.entries(f, pe.type_dir(f, RT_GROUP_ICON)?)?;
    let (_, at) = if index >= 0 {
        *groups.get(usize::try_from(index).ok()?)?
    } else {
        let id = index.checked_neg().and_then(|i| u32::try_from(i).ok()).filter(|&i| i <= 0xFFFF)?;
        *groups.iter().find(|(name, _)| *name == id)?
    };
    let group = pe.first_leaf(f, at)?;
    if u16_at(&group, 0)? != 0 || u16_at(&group, 2)? != 1 {
        return None;
    }
    let count = usize::from(u16_at(&group, 4)?);
    let entries: Vec<&[u8]> = group.get(6..6 + count * 14)?.chunks_exact(14).collect();
    let sides: Vec<(u32, u16)> = entries.iter().map(|e| (side(e[0]), u16_at(e, 6).unwrap_or(0))).collect();
    let id = u32::from(u16_at(entries.get(pick(&sides, px)?)?, 12)?);
    let icons = pe.entries(f, pe.type_dir(f, RT_ICON)?)?;
    let (_, at) = *icons.iter().find(|(name, _)| *name == id)?;
    let img = pe.first_leaf(f, at)?;
    image_ok(&img).then_some(img)
}

#[derive(Clone, Copy)]
struct Section {
    va: u64,
    raw_size: u64,
    raw_ptr: u64,
}

/// A PE file's sections and the file range of its resource directory (from its start to the end of its section).
struct Pe {
    sections: Vec<Section>,
    rsrc: (u64, u64),
}

impl Pe {
    /// The headers of a PE file with a resource directory; None for anything else.
    fn read<R: ReadAt + ?Sized>(f: &R) -> Option<Pe> {
        let dos = read(f, 0, 64)?;
        if !dos.starts_with(b"MZ") {
            return None;
        }
        let nt = u64::from(u32_at(&dos, 0x3C)?);
        let head = read(f, nt, 24)?;
        if !head.starts_with(b"PE\0\0") {
            return None;
        }
        let count = usize::from(u16_at(&head, 6)?);
        let opt_size = usize::from(u16_at(&head, 20)?);
        let opt = read(f, nt + 24, opt_size)?;
        let dirs = match u16_at(&opt, 0)? {
            0x10B => 96,
            0x20B => 112,
            _ => return None,
        };
        if u32_at(&opt, dirs - 4)? < 3 || count > MAX_SECTIONS {
            return None;
        }
        let rva = u64::from(u32_at(&opt, dirs + 16)?);
        if rva == 0 {
            return None;
        }
        let table = read(f, nt + 24 + opt_size as u64, count * 40)?;
        // A section whose raw data runs past the end of the file is never read from.
        let sections: Vec<Section> = table
            .chunks_exact(40)
            .map(|s| Section {
                va: u64::from(u32_at(s, 12).unwrap_or(0)),
                raw_size: u64::from(u32_at(s, 16).unwrap_or(0)),
                raw_ptr: u64::from(u32_at(s, 20).unwrap_or(0)),
            })
            .filter(|s| s.raw_ptr + s.raw_size <= f.size())
            .collect();
        let home = sections.iter().find(|s| rva >= s.va && rva - s.va < s.raw_size)?;
        let rsrc = (home.raw_ptr + (rva - home.va), home.raw_ptr + home.raw_size);
        Some(Pe { sections, rsrc })
    }

    /// The file offset of `len` bytes at `rva`, all inside one section's raw data.
    fn file_offset(&self, rva: u64, len: u64) -> Option<u64> {
        let inside = |s: &&Section| rva >= s.va && (rva - s.va).checked_add(len).is_some_and(|e| e <= s.raw_size);
        let s = self.sections.iter().find(inside)?;
        Some(s.raw_ptr + (rva - s.va))
    }

    /// `len` bytes at `rel` from the resource directory's start, all inside its section.
    fn rsrc_bytes<R: ReadAt + ?Sized>(&self, f: &R, rel: u32, len: usize) -> Option<Vec<u8>> {
        let at = self.rsrc.0 + u64::from(rel);
        if at.checked_add(len as u64)? > self.rsrc.1 {
            return None;
        }
        read(f, at, len)
    }

    /// The (name, offset) entries of the directory at `rel`, named ones first as stored.
    fn entries<R: ReadAt + ?Sized>(&self, f: &R, rel: u32) -> Option<Vec<(u32, u32)>> {
        let head = self.rsrc_bytes(f, rel, 16)?;
        let count = usize::from(u16_at(&head, 12)?) + usize::from(u16_at(&head, 14)?);
        let body = self.rsrc_bytes(f, rel.checked_add(16)?, count * 8)?;
        Some(body.chunks_exact(8).map(|e| (u32_at(e, 0).unwrap_or(0), u32_at(e, 4).unwrap_or(0))).collect())
    }

    /// The subdirectory of the resource type `id` in the root directory.
    fn type_dir<R: ReadAt + ?Sized>(&self, f: &R, id: u32) -> Option<u32> {
        let (_, at) = self.entries(f, 0)?.into_iter().find(|(name, _)| *name == id)?;
        (at & HIGH != 0).then_some(at & !HIGH)
    }

    /// The data of the first language under a name's entry `at` (a subdirectory whose first entry is a leaf).
    fn first_leaf<R: ReadAt + ?Sized>(&self, f: &R, at: u32) -> Option<Vec<u8>> {
        if at & HIGH == 0 {
            return None;
        }
        let (_, leaf) = *self.entries(f, at & !HIGH)?.first()?;
        if leaf & HIGH != 0 {
            return None;
        }
        let entry = self.rsrc_bytes(f, leaf, 16)?;
        let (rva, size) = (u64::from(u32_at(&entry, 0)?), u32_at(&entry, 4)?);
        let len = usize::try_from(size).ok()?;
        read(f, self.file_offset(rva, u64::from(size))?, len)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A resource name: an id, or a string (stored before the ids).
    #[derive(Clone)]
    enum N {
        Id(u32),
        Str(&'static str),
    }

    /// The names of one resource type, each with its data.
    type Names = Vec<(N, Vec<u8>)>;

    /// The bytes of a resource section at `base_rva` holding `types` (type id, then each name and its data), one
    /// language each.
    fn rsrc(types: &[(u32, Names)], base_rva: u32) -> Vec<u8> {
        let dir = |n: usize| 16 + 8 * n;
        let mut at = dir(types.len());
        let type_at: Vec<usize> = types
            .iter()
            .map(|(_, names)| {
                let here = at;
                at += dir(names.len());
                here
            })
            .collect();
        let all = types.iter().map(|(_, names)| names.len()).sum::<usize>();
        let (mut lang_at, mut entry_at) = (Vec::new(), Vec::new());
        for _ in 0..all {
            lang_at.push(at);
            at += dir(1);
        }
        for _ in 0..all {
            entry_at.push(at);
            at += 16;
        }
        let mut out = vec![0u8; at];
        let put32 = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        let put16 = |b: &mut Vec<u8>, at: usize, v: u16| b[at..at + 2].copy_from_slice(&v.to_le_bytes());
        put16(&mut out, 14, types.len() as u16);
        let mut k = 0;
        for (t, (id, names)) in types.iter().enumerate() {
            put32(&mut out, 16 + 8 * t, *id);
            put32(&mut out, 16 + 8 * t + 4, HIGH | type_at[t] as u32);
            let named = names.iter().filter(|(n, _)| matches!(n, N::Str(_))).count();
            put16(&mut out, type_at[t] + 12, named as u16);
            put16(&mut out, type_at[t] + 14, (names.len() - named) as u16);
            for (j, (name, data)) in names.iter().enumerate() {
                let e = type_at[t] + 16 + 8 * j;
                let name_value = match name {
                    N::Id(i) => *i,
                    N::Str(s) => {
                        let here = out.len();
                        out.extend_from_slice(&(s.len() as u16).to_le_bytes());
                        out.extend(s.encode_utf16().flat_map(|u| u.to_le_bytes()));
                        HIGH | here as u32
                    }
                };
                put32(&mut out, e, name_value);
                put32(&mut out, e + 4, HIGH | lang_at[k] as u32);
                put16(&mut out, lang_at[k] + 14, 1);
                put32(&mut out, lang_at[k] + 16, 0x409);
                put32(&mut out, lang_at[k] + 20, entry_at[k] as u32);
                while out.len() % 4 != 0 {
                    out.push(0);
                }
                let data_at = out.len();
                out.extend_from_slice(data);
                put32(&mut out, entry_at[k], base_rva + data_at as u32);
                put32(&mut out, entry_at[k] + 4, data.len() as u32);
                k += 1;
            }
        }
        out
    }

    const RSRC_RVA: u32 = 0x1000;
    const RSRC_PTR: usize = 0x200;

    /// A PE32+ file (PE32 when `pe32`) with one section, the resource section `section`.
    fn pe(section: &[u8], pe32: bool) -> Vec<u8> {
        let mut b = vec![0u8; 0x40];
        b[..2].copy_from_slice(b"MZ");
        b[0x3C..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        b.extend_from_slice(b"PE\0\0");
        let opt_size: u16 = if pe32 { 0xE0 } else { 0xF0 };
        let mut coff = vec![0u8; 20];
        coff[..2].copy_from_slice(&0x8664u16.to_le_bytes());
        coff[2..4].copy_from_slice(&1u16.to_le_bytes());
        coff[16..18].copy_from_slice(&opt_size.to_le_bytes());
        b.extend(coff);
        let mut opt = vec![0u8; usize::from(opt_size)];
        let (magic, dirs): (u16, usize) = if pe32 { (0x10B, 96) } else { (0x20B, 112) };
        opt[..2].copy_from_slice(&magic.to_le_bytes());
        opt[dirs - 4..dirs].copy_from_slice(&16u32.to_le_bytes());
        opt[dirs + 16..dirs + 20].copy_from_slice(&RSRC_RVA.to_le_bytes());
        opt[dirs + 20..dirs + 24].copy_from_slice(&(section.len() as u32).to_le_bytes());
        b.extend(opt);
        let raw_size = section.len().div_ceil(0x200) * 0x200;
        let mut sec = vec![0u8; 40];
        sec[..6].copy_from_slice(b".rsrc\0");
        sec[8..12].copy_from_slice(&(section.len() as u32).to_le_bytes());
        sec[12..16].copy_from_slice(&RSRC_RVA.to_le_bytes());
        sec[16..20].copy_from_slice(&(raw_size as u32).to_le_bytes());
        sec[20..24].copy_from_slice(&(RSRC_PTR as u32).to_le_bytes());
        b.extend(sec);
        b.resize(RSRC_PTR, 0);
        b.extend_from_slice(section);
        b.resize(RSRC_PTR + raw_size, 0);
        b
    }

    /// A 32-bit DIB icon image of `w` pixels a side, every pixel `argb`, with its mask.
    pub(crate) fn dib(w: u32, argb: u32) -> Vec<u8> {
        let mut b = Vec::new();
        for v in [40u32, w, 2 * w] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&32u16.to_le_bytes());
        b.resize(40, 0);
        for _ in 0..w * w {
            b.extend_from_slice(&argb.to_le_bytes());
        }
        b.resize(b.len() + (w.div_ceil(32) * 4 * w) as usize, 0);
        b
    }

    /// An icon group naming (side, bits, icon id) entries.
    fn group(entries: &[(u8, u16, u16)]) -> Vec<u8> {
        let mut b = [0u16, 1, entries.len() as u16].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        for &(side, bits, id) in entries {
            b.extend_from_slice(&[side, side, 0, 0]);
            b.extend_from_slice(&1u16.to_le_bytes());
            b.extend_from_slice(&bits.to_le_bytes());
            b.extend_from_slice(&0u32.to_le_bytes());
            b.extend_from_slice(&id.to_le_bytes());
        }
        b
    }

    /// An icon file holding `images` as (side, bits, data).
    pub(crate) fn ico(images: &[(u8, u16, Vec<u8>)]) -> Vec<u8> {
        let mut b = [0u16, 1, images.len() as u16].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let mut at = 6 + 16 * images.len();
        for (side, bits, data) in images {
            b.extend_from_slice(&[*side, *side, 0, 0]);
            b.extend_from_slice(&1u16.to_le_bytes());
            b.extend_from_slice(&bits.to_le_bytes());
            b.extend_from_slice(&(data.len() as u32).to_le_bytes());
            b.extend_from_slice(&(at as u32).to_le_bytes());
            at += data.len();
        }
        for (_, _, data) in images {
            b.extend_from_slice(data);
        }
        b
    }

    /// A PE whose icon groups are: "MAIN" (named) with 16 and 32 pixel images, id 5 with a 48 pixel image, id 9 with
    /// a 16 pixel one. Each image's pixel value tells which it is.
    pub(crate) fn sample(pe32: bool) -> Vec<u8> {
        let icons = vec![
            (N::Id(1), dib(16, 0xFF00_0001)),
            (N::Id(2), dib(32, 0xFF00_0002)),
            (N::Id(3), dib(48, 0xFF00_0003)),
            (N::Id(4), dib(16, 0xFF00_0004)),
        ];
        let groups = vec![
            (N::Str("MAIN"), group(&[(16, 32, 1), (32, 32, 2)])),
            (N::Id(5), group(&[(48, 32, 3)])),
            (N::Id(9), group(&[(16, 32, 4)])),
        ];
        pe(&rsrc(&[(RT_ICON, icons), (RT_GROUP_ICON, groups)], RSRC_RVA), pe32)
    }

    /// Which sample image came back: the low byte of its first pixel.
    fn which(img: Option<Vec<u8>>) -> Option<u8> {
        img.and_then(|i| i.get(40).copied())
    }

    #[test]
    fn pick_prefers_the_smallest_side_that_fits_then_the_most_bits() {
        let e = [(16, 32), (32, 8), (32, 32), (48, 32), (256, 32)];
        assert_eq!(pick(&e, 16), Some(0));
        assert_eq!(pick(&e, 20), Some(2));
        assert_eq!(pick(&e, 32), Some(2));
        assert_eq!(pick(&e, 40), Some(3));
        assert_eq!(pick(&e, 300), Some(4), "nothing fits: the largest");
        assert_eq!(pick(&[], 32), None);
    }

    #[test]
    fn icon_groups_are_counted_in_directory_order_or_named_by_id() {
        for pe32 in [false, true] {
            let f = sample(pe32);
            let f: &[u8] = &f;
            assert_eq!(which(icon_image(f, 0, 16)), Some(1), "the first group, named, at 16");
            assert_eq!(which(icon_image(f, 0, 32)), Some(2), "the first group at 32");
            assert_eq!(which(icon_image(f, 1, 32)), Some(3), "the second group (id 5)");
            assert_eq!(which(icon_image(f, 2, 32)), Some(4), "the third group (id 9)");
            assert_eq!(icon_image(f, 3, 32), None, "no fourth group");
            assert_eq!(which(icon_image(f, -9, 32)), Some(4), "the group whose id is 9");
            assert_eq!(which(icon_image(f, -5, 32)), Some(3), "the group whose id is 5");
            assert_eq!(icon_image(f, -1, 32), None, "no group with id 1");
            assert_eq!(icon_image(f, i32::MIN, 32), None);
            assert_eq!(icon_image(f, -0x1_0000, 32), None);
            assert!(has_icon_groups(f));
        }
    }

    #[test]
    fn a_pe_without_icon_groups_has_none() {
        let only_icons = pe(&rsrc(&[(RT_ICON, vec![(N::Id(1), dib(16, 0xFF00_0001))])], RSRC_RVA), false);
        let f: &[u8] = &only_icons;
        assert!(!has_icon_groups(f));
        assert_eq!(icon_image(f, 0, 16), None);
        // A group naming an icon the file does not have.
        let lost = pe(&rsrc(&[(RT_GROUP_ICON, vec![(N::Id(1), group(&[(16, 32, 7)]))])], RSRC_RVA), false);
        assert_eq!(icon_image(&lost[..], 0, 16), None);
    }

    #[test]
    fn icon_files_give_their_best_image_at_index_zero_only() {
        let f = ico(&[(16, 32, dib(16, 0xFF00_0001)), (32, 32, dib(32, 0xFF00_0002)), (0, 32, dib(64, 0xFF00_0003))]);
        let f: &[u8] = &f;
        assert_eq!(which(icon_image(f, 0, 16)), Some(1));
        assert_eq!(which(icon_image(f, 0, 24)), Some(2));
        assert_eq!(which(icon_image(f, 0, 100)), Some(3), "a side byte of 0 is 256");
        assert_eq!(icon_image(f, 1, 16), None);
        assert_eq!(icon_image(f, -1, 16), None);
        // A cursor file (type 2) and a 16-bit executable are not read.
        let mut cursor = f.to_vec();
        cursor[2] = 2;
        assert_eq!(icon_image(&cursor[..], 0, 16), None);
        let mut ne = [0u8; 0x80];
        ne[..2].copy_from_slice(b"MZ");
        ne[0x3C] = 0x40;
        ne[0x40..0x42].copy_from_slice(b"NE");
        assert_eq!(icon_image(&ne[..], 0, 16), None);
        assert_eq!(icon_image(&[][..], 0, 16), None);
    }

    #[test]
    fn image_checks() {
        assert!(image_ok(&dib(32, 0xFF00_0000)));
        assert!(image_ok(&dib(256, 0xFF00_0000)));
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&256u32.to_be_bytes());
        png.extend_from_slice(&256u32.to_be_bytes());
        png.resize(33, 0);
        assert!(image_ok(&png));
        let mut wide_png = png.clone();
        wide_png[16..20].copy_from_slice(&5000u32.to_be_bytes());
        assert!(!image_ok(&wide_png), "a PNG too large");
        assert!(!image_ok(&png[..32]), "a PNG header cut short");
        let set = |at: usize, v: u32| {
            let mut d = dib(16, 0);
            d[at..at + 4].copy_from_slice(&v.to_le_bytes());
            d
        };
        for (what, d) in [
            ("header size", set(0, 12)),
            ("no width", set(4, 0)),
            ("too wide", set(4, 300)),
            ("odd height", set(8, 31)),
            ("no height", set(8, 0)),
            ("negative height", set(8, u32::MAX)),
            ("compressed", set(16, 1)),
            ("palette past 8 bits", set(32, 300)),
        ] {
            assert!(!image_ok(&d), "{what}");
        }
        let mut d = dib(16, 0);
        d[14..16].copy_from_slice(&7u16.to_le_bytes());
        assert!(!image_ok(&d), "7 bits");
        let d = dib(16, 0);
        assert!(!image_ok(&d[..d.len() - 16 * 16 * 4 - 1]), "rows past the data");
        let mut d8 = dib(16, 0);
        d8[14..16].copy_from_slice(&8u16.to_le_bytes());
        d8.resize(40 + 256 * 4 + 16 * 16 + 4 * 16 - 1, 0);
        assert!(!image_ok(&d8), "an 8-bit image without its whole mask");
        d8.push(0);
        assert!(image_ok(&d8), "an 8-bit image with its palette, rows and mask");
    }

    /// Every pointer of a PE is checked: a resource directory, a data entry or a section outside the file or its
    /// section give nothing.
    #[test]
    fn broken_pe_pointers_give_nothing() {
        let good = sample(false);
        assert!(icon_image(&good[..], 0, 16).is_some());
        let nt = 0x40usize;
        let opt = nt + 24;
        let sec = opt + 0xF0;
        let field = |at: usize, v: u32| {
            let mut b = good.clone();
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
            b
        };
        for (what, b) in [
            ("e_lfanew past the end", field(0x3C, 0x7FFF_FFF0)),
            ("e_lfanew at the end", field(0x3C, good.len() as u32 - 8)),
            ("resource rva outside every section", field(opt + 112 + 16, 0x9000)),
            ("section raw data past the end", field(sec + 20, 0x7FFF_0000)),
            ("section raw size past the end", field(sec + 16, 0x7FFF_0000)),
            ("no data directories", field(opt + 108, 2)),
            ("a type directory past the section", field(RSRC_PTR + 16 + 8 + 4, HIGH | 0x7FFF_0000)),
        ] {
            assert_eq!(icon_image(&b[..], 0, 16), None, "{what}");
        }
        let mut b = good.clone();
        b[opt..opt + 2].copy_from_slice(&0x30Bu16.to_le_bytes());
        assert_eq!(icon_image(&b[..], 0, 16), None, "an unknown optional header");
        let mut b = good.clone();
        b[nt..nt + 2].copy_from_slice(b"PX");
        assert_eq!(icon_image(&b[..], 0, 16), None, "no PE signature");
        let mut b = good.clone();
        b[nt + 6..nt + 8].copy_from_slice(&5000u16.to_le_bytes());
        assert_eq!(icon_image(&b[..], 0, 16), None, "a section table past the end");
        // Every data entry pointed outside the section, then given a size past it.
        let s = &good[RSRC_PTR..];
        let entries: Vec<usize> = (0..s.len() - 16)
            .step_by(4)
            .filter(|&i| u32_at(s, i).is_some_and(|rva| (RSRC_RVA..RSRC_RVA + 0x1000).contains(&rva)))
            .filter(|&i| u32_at(s, i + 12) == Some(0) && u32_at(s, i + 4).is_some_and(|n| n > 0 && n < 0x10000))
            .collect();
        assert!(!entries.is_empty());
        for e in entries {
            for (rva, size) in [(0x9000u32, None), (RSRC_RVA, Some(0x10_0000u32))] {
                let mut b = good.clone();
                b[RSRC_PTR + e..RSRC_PTR + e + 4].copy_from_slice(&rva.to_le_bytes());
                if let Some(n) = size {
                    b[RSRC_PTR + e + 4..RSRC_PTR + e + 8].copy_from_slice(&n.to_le_bytes());
                }
                let got = icon_image(&b[..], 0, 16).or(icon_image(&b[..], 0, 32));
                assert!(got.as_ref().is_none_or(|i| image_ok(i)));
            }
        }
    }

    fn rng(seed: &mut u64) -> u64 {
        *seed ^= *seed >> 12;
        *seed ^= *seed << 25;
        *seed ^= *seed >> 27;
        seed.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Malformed PE and icon files: random bytes of the headers, directories and groups overwritten with random or
    /// extreme values, and random cuts. None panics, and every image returned passes image_ok and fits the file.
    #[test]
    fn malformed_files_never_panic() {
        let extremes = [0u8, 0xFF, 0x7F, 0x80, 0x01, 0x10];
        let mut seed = 0x0123_4567_89AB_CDEFu64;
        let pe_file = sample(false);
        let ico_file = ico(&[(16, 32, dib(16, 1)), (32, 32, dib(32, 2))]);
        for (file, hot) in [(&pe_file, RSRC_PTR + 0x200), (&ico_file, 6 + 32 + 48)] {
            for _ in 0..10_000 {
                let mut b = file.clone();
                for _ in 0..1 + rng(&mut seed) % 4 {
                    // Mostly in the structures, sometimes anywhere.
                    let span = if rng(&mut seed).is_multiple_of(4) { b.len() } else { hot.min(b.len()) };
                    let at = (rng(&mut seed) % span as u64) as usize;
                    let r = rng(&mut seed);
                    b[at] = if r.is_multiple_of(2) {
                        extremes[(r >> 8) as usize % extremes.len()]
                    } else {
                        (r >> 16) as u8
                    };
                }
                if rng(&mut seed).is_multiple_of(5) {
                    b.truncate((rng(&mut seed) % b.len() as u64) as usize);
                }
                let index = [0, 1, 2, -5, -9, i32::MIN][(rng(&mut seed) % 6) as usize];
                let px = [16u16, 32, 48, 256][(rng(&mut seed) % 4) as usize];
                let got = icon_image(&b[..], index, px);
                assert!(got.is_none_or(|i| image_ok(&i) && i.len() <= b.len()));
                let _ = has_icon_groups(&b[..]);
            }
        }
    }
}
