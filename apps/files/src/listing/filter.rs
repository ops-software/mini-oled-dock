//! The name filter (ST4): a case- and accent-insensitive substring of the name. ASCII names against an ASCII query
//! (the common case) are compared byte by byte with an ASCII fold; any other pair is folded (lower case, accents
//! removed) first. The view filter adds the families of a name (the Filter menu) to the query.

use oled_ui::art::{family_of_ext, Family};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterQuery {
    pub text: Box<str>,
} // v1: case-insensitive substring of the name

/// The letter a lower-case accented letter stands for (Latin-1 and Latin Extended-A); None for any other.
fn base_letter(c: char) -> Option<char> {
    Some(match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ĥ' | 'ħ' => 'h',
        'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
        'ĵ' => 'j',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' => 's',
        'ţ' | 'ť' | 'ŧ' => 't',
        'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
        'ŵ' => 'w',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        _ => return None,
    })
}

/// A name as the search compares it: lower case, accents removed (a combining mark is dropped, an accented letter
/// becomes its base letter; the sharp s stays itself).
pub fn fold_search(name: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(name);
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        for l in c.to_lowercase() {
            if ('\u{300}'..='\u{36f}').contains(&l) {
                continue;
            }
            out.push(base_letter(l).unwrap_or(l));
        }
    }
    out.into_bytes()
}

/// A query prepared once for a whole list.
pub(crate) struct Needle {
    lower: Vec<u8>,
    ascii: bool,
}

impl Needle {
    pub fn new(q: &FilterQuery) -> Self {
        let lower = fold_search(q.text.as_bytes());
        let ascii = lower.is_ascii();
        Needle { lower, ascii }
    }

    pub fn is_empty(&self) -> bool {
        self.lower.is_empty()
    }

    pub fn matches(&self, name: &[u8]) -> bool {
        let n = self.lower.len();
        if n == 0 {
            return true;
        }
        match (self.ascii, name.is_ascii()) {
            (true, true) => name.windows(n).any(|w| w.eq_ignore_ascii_case(&self.lower)),
            (false, true) => false, // the folded query holds a non-ASCII character that no ASCII name has
            _ => fold_search(name).windows(n).any(|w| w == self.lower.as_slice()),
        }
    }
}

/// The families the Filter menu offers: folders, then the kinds of file by extension, then the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NameFamily {
    Folders,
    Documents,
    Sheets,
    Images,
    Audio,
    Video,
    Archives,
    Programs,
    Other,
}

impl NameFamily {
    /// Every family, in the menu's order.
    pub const ALL: [NameFamily; 9] = [
        NameFamily::Folders,
        NameFamily::Documents,
        NameFamily::Sheets,
        NameFamily::Images,
        NameFamily::Audio,
        NameFamily::Video,
        NameFamily::Archives,
        NameFamily::Programs,
        NameFamily::Other,
    ];

    fn bit(self) -> u16 {
        1 << (self as u16)
    }
}

/// The extensions of the Programs family.
const PROGRAMS: [&str; 6] = ["exe", "msi", "bat", "cmd", "ps1", "scr"];

/// The family of an entry: a folder, else its extension's family (Document, PDF and text files are Documents;
/// spreadsheets and presentations Sheets), Programs by extension, anything else Other.
pub fn family_of(is_dir: bool, ext: &[u8]) -> NameFamily {
    if is_dir {
        return NameFamily::Folders;
    }
    let Ok(ext) = std::str::from_utf8(ext) else { return NameFamily::Other };
    if PROGRAMS.iter().any(|p| p.eq_ignore_ascii_case(ext)) {
        return NameFamily::Programs;
    }
    match family_of_ext(ext) {
        Some(Family::Document | Family::Pdf | Family::Text) => NameFamily::Documents,
        Some(Family::Sheet | Family::Presentation) => NameFamily::Sheets,
        Some(Family::Image) => NameFamily::Images,
        Some(Family::Audio) => NameFamily::Audio,
        Some(Family::Video) => NameFamily::Video,
        Some(Family::Archive) => NameFamily::Archives,
        None => NameFamily::Other,
    }
}

/// A set of families (empty: every family passes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FamilySet(u16);

impl FamilySet {
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn contains(self, f: NameFamily) -> bool {
        self.0 & f.bit() != 0
    }

    /// The set with `f` flipped.
    pub fn toggled(self, f: NameFamily) -> FamilySet {
        FamilySet(self.0 ^ f.bit())
    }

    /// Whether an entry of family `f` passes: any family when the set is empty.
    pub fn passes(self, f: NameFamily) -> bool {
        self.is_empty() || self.contains(f)
    }

    /// The families in the set, in the menu's order.
    pub fn members(self) -> Vec<NameFamily> {
        NameFamily::ALL.into_iter().filter(|f| self.contains(*f)).collect()
    }
}

/// What the open folder is narrowed to: a name search and a set of families, together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewFilter {
    pub query: Box<str>,
    pub families: FamilySet,
}

impl ViewFilter {
    /// Whether it narrows the list at all.
    pub fn is_active(&self) -> bool {
        !self.query.is_empty() || !self.families.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::super::store::tests::{batch, names, order_names, store};
    use super::super::store::EntryStore;
    use super::super::Gen;
    use super::*;

    fn q(t: &str) -> FilterQuery {
        FilterQuery { text: t.into() }
    }

    #[test]
    fn filter_subsequence_of_order() {
        let mut s = store();
        s.append(batch(1, &names(400), true));
        s.merge_pending();
        let all = order_names(&s);
        let got = s.filter(&q("ta"), Gen(1));
        let names_got: Vec<String> =
            got.0.iter().map(|id| String::from_utf8(s.name(*id).unwrap().to_vec()).unwrap()).collect();
        let want: Vec<String> = all.iter().filter(|n| n.to_lowercase().contains("ta")).cloned().collect();
        assert!(!want.is_empty() && want.len() < all.len());
        assert_eq!(names_got, want, "the matches, in the order of order()");
        assert_eq!(s.filter(&q(""), Gen(1)), *s.order(), "no text: every row");
        assert!(s.filter(&q("no such name"), Gen(1)).0.is_empty());
    }

    #[test]
    fn filter_case_folds() {
        let mut s = store();
        s.append(batch(1, &[("Straße.TXT".into(), 0x20), ("ÉCOLE".into(), 0x20), ("plain".into(), 0x20)], true));
        s.merge_pending();
        let count = |t: &str| s.filter(&q(t), Gen(1)).0.len();
        assert_eq!(count("txt"), 1);
        assert_eq!(count("TXT"), 1);
        assert_eq!(count("école"), 1);
        assert_eq!(count("École"), 1);
        assert_eq!(count("ss"), 0, "sharp s is not folded to ss");
        assert_eq!(count("ß"), 1);
        assert_eq!(count("é"), 2, "an accent does not tell names apart: the e of Straße and of ÉCOLE");
        assert_eq!(count("LAIN"), 1);
    }

    #[test]
    fn filter_ignores_accents_both_ways() {
        let mut s = store();
        s.append(batch(
            1,
            &[("Café menu.txt".into(), 0x20), ("cafe-bar.txt".into(), 0x20), ("Naïve.doc".into(), 0x20)],
            true,
        ));
        s.merge_pending();
        let count = |t: &str| s.filter(&q(t), Gen(1)).0.len();
        assert_eq!(count("cafe"), 2, "plain letters find the accented name");
        assert_eq!(count("café"), 2, "an accented query finds the plain name");
        assert_eq!(count("NAIVE"), 1);
        assert_eq!(count("naïve"), 1);
        assert_eq!(count("menu.t"), 1, "a substring, not a prefix");
        assert_eq!(count("zzz"), 0);
    }

    #[test]
    fn folding_keeps_the_sharp_s_and_drops_combining_marks() {
        assert_eq!(fold_search("Straße".as_bytes()), "straße".as_bytes());
        assert_eq!(fold_search("e\u{301}".as_bytes()), b"e", "e and a combining acute");
        assert_eq!(fold_search("ÀÉÎÕÜ".as_bytes()), b"aeiou");
    }

    #[test]
    fn families_by_extension() {
        let f = |d: bool, e: &str| family_of(d, e.as_bytes());
        assert_eq!(f(true, ""), NameFamily::Folders);
        for e in ["doc", "docx", "pdf", "txt", "md", "RTF"] {
            assert_eq!(f(false, e), NameFamily::Documents, "{e}");
        }
        for e in ["xls", "xlsx", "csv", "ppt", "pptx"] {
            assert_eq!(f(false, e), NameFamily::Sheets, "{e}");
        }
        assert_eq!(f(false, "png"), NameFamily::Images);
        assert_eq!(f(false, "flac"), NameFamily::Audio);
        assert_eq!(f(false, "mkv"), NameFamily::Video);
        assert_eq!(f(false, "zip"), NameFamily::Archives);
        for e in ["exe", "msi", "bat", "cmd", "ps1", "SCR"] {
            assert_eq!(f(false, e), NameFamily::Programs, "{e}");
        }
        assert_eq!(f(false, "xyz"), NameFamily::Other);
        assert_eq!(f(false, ""), NameFamily::Other);
    }

    #[test]
    fn the_view_filter_narrows_the_order_and_counts_what_it_hides() {
        let mut s = store();
        s.append(batch(
            1,
            &[
                ("data".into(), 0x10),
                ("a.png".into(), 0x20),
                ("b.JPG".into(), 0x20),
                ("c.txt".into(), 0x20),
                ("ab.mp3".into(), 0x20),
                (".hidden.png".into(), 0x22),
            ],
            true,
        ));
        s.merge_pending();
        let shown = |s: &EntryStore| order_names(s);
        assert_eq!(shown(&s).len(), 5);
        let only = |families: FamilySet, text: &str| ViewFilter { query: text.into(), families };
        s.set_view_filter(only(FamilySet::default().toggled(NameFamily::Images), ""));
        assert_eq!(shown(&s), ["a.png", "b.JPG"]);
        // A row the filter hides has no row at all: the table drops it from the selection and the focus.
        let id = |s: &EntryStore, n: &str| s.find(n.as_bytes()).expect("the entry is live");
        assert_eq!(s.row_of(id(&s, "c.txt")), None);
        assert_eq!(s.row_of(id(&s, "b.JPG")), Some(1));
        assert_eq!(s.unfiltered_len(), 5, "the hidden file is not counted, the other kinds are");
        s.set_view_filter(only(FamilySet::default().toggled(NameFamily::Images).toggled(NameFamily::Folders), "a"));
        assert_eq!(shown(&s), ["data", "a.png"], "a folder with an a in it, and the image: both families and the text");
        s.set_view_filter(ViewFilter::default());
        assert_eq!(shown(&s).len(), 5, "no filter: the whole order again");
    }

    #[test]
    fn family_sets_toggle_and_pass() {
        let none = FamilySet::default();
        assert!(none.passes(NameFamily::Other), "an empty set lets everything through");
        let imgs = none.toggled(NameFamily::Images).toggled(NameFamily::Video);
        assert!(imgs.passes(NameFamily::Images) && imgs.passes(NameFamily::Video));
        assert!(!imgs.passes(NameFamily::Audio));
        assert_eq!(imgs.members(), vec![NameFamily::Images, NameFamily::Video]);
        assert!(imgs.toggled(NameFamily::Images).toggled(NameFamily::Video).is_empty());
        assert!(!ViewFilter::default().is_active());
    }

    #[test]
    fn filter_stale_gen_is_empty() {
        let mut s = store();
        s.append(batch(1, &names(20), true));
        s.merge_pending();
        assert!(s.filter(&q("a"), Gen(2)).0.is_empty());
        assert!(!s.filter(&q("a"), Gen(1)).0.is_empty());
    }
}
