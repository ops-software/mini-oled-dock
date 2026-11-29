//! The search in the open folder, the Filter menu and the nothing-found state (P3-files-app 1.9): what typing does
//! after the debounce, the Esc ladder, the chords, the per-tab state and its clearing on navigation. Plain tests over
//! the fakes through the kit's Harness: no window, no file system.

use files_engine::fakes::{self, Fakes, FT_2026_11_21};
use files_engine::format::Fmt;
use files_engine::listing::{NameFamily, WidePath};
use files_engine::tab::TABLE_ID;
use files_engine::toolmenus::filter_pick;
use files_engine::view::states;
use files_engine::window::FilesScreen;
use oled_trust::frame::files::Location;
use oled_ui::harness::Harness;
use oled_ui::host::AppMsg;
use oled_ui::model::ListModel;
use oled_ui::{
    CaptionHit, CommandId, CommandTable, Event, EventCx, LayoutCx, NodeId, PaintCx, PointP, Reply, Screen, SizeL,
    SizeP, Tokens, UiLang,
};

fn wp(s: &str) -> WidePath {
    WidePath::parse(s).unwrap()
}

fn day(n: i64) -> i64 {
    FT_2026_11_21 - n * 864_000_000_000
}

/// What a test asks the screen to do from inside its own event, where an EventCx exists.
enum Op {
    Pick(u32),
}

struct Wrap(FilesScreen);

impl Screen for Wrap {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        self.0.layout(cx, avail)
    }
    fn paint(&self, cx: &mut PaintCx) {
        self.0.paint(cx)
    }
    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        self.0.event(cx, ev)
    }
    fn data(&mut self, cx: &mut EventCx, msg: AppMsg) -> Reply {
        match msg.downcast::<Op>() {
            Ok(op) => {
                match *op {
                    Op::Pick(id) => {
                        self.0.event(cx, &Event::Command(CommandId(id)));
                    }
                }
                Reply::Relayout
            }
            Err(msg) => self.0.data(cx, msg),
        }
    }
    fn commands(&self) -> &CommandTable {
        self.0.commands()
    }
    fn caption_hit(&self, p: PointP) -> CaptionHit {
        self.0.caption_hit(p)
    }
}

struct Win {
    f: Fakes,
    h: Harness<Wrap>,
}

const ROOT: &str = r"C:\made-up\reports";

fn reports() -> Vec<(&'static str, bool, u64, i64)> {
    vec![
        ("invoices", true, 0, day(3)),
        ("projects", true, 0, day(9)),
        ("notes.txt", false, 1_200, day(1)),
        ("report-final-v2.pdf", false, 3_400_000, day(5)),
        ("photos-raw.zip", false, 90_000_000, day(40)),
    ]
}

fn window(rows: &[(&str, bool, u64, i64)], width: i32) -> Win {
    let f = Fakes::new();
    f.enumr.queue(&wp(ROOT), fakes::listing(rows));
    f.enumr.queue(&wp(&format!(r"{ROOT}\invoices")), fakes::listing(&[("a.txt", false, 1, day(1))]));
    let shared = f.shared(UiLang::EN);
    *shared.fmt.borrow_mut() = std::rc::Rc::new(Fmt::fixed_en());
    let tab = shared.new_tab();
    let screen = FilesScreen::new(shared, 1, Location::Fs(wp(ROOT)), None, tab);
    let mut h = Harness::new(Wrap(screen), SizeL { w: width, h: 500 }, 96, Tokens::oled());
    h.render();
    f.pump(&mut h, 1);
    h.render();
    Win { f, h }
}

impl Win {
    fn fs(&self) -> &FilesScreen {
        &self.h.screen().0
    }

    fn pump(&mut self) {
        self.f.pump(&mut self.h, 1);
        self.h.render();
    }

    fn rows(&self) -> usize {
        ListModel::len(self.fs().tabs().active().table.model())
    }

    fn labels(&self) -> Vec<String> {
        let m = self.fs().tabs().active().table.model();
        (0..ListModel::len(m)).map(|r| m.label(r).to_string()).collect()
    }

    fn focused_label(&self) -> Option<String> {
        let t = &self.fs().tabs().active().table;
        let row = t.model().row_of(t.focused()?)?;
        Some(t.model().label(row).to_string())
    }

    fn field(&self) -> NodeId {
        self.fs().toolbar().search().field_node()
    }

    fn in_field(&self) -> bool {
        self.h.focused() == Some(self.field())
    }

    fn in_list(&self) -> bool {
        self.h.focused().is_some_and(|n| n.owner() == TABLE_ID)
    }

    fn type_in(&mut self, text: &str) {
        self.h.key("Ctrl+F");
        self.h.type_text(text);
        self.h.render();
    }

    fn settle_search(&mut self) {
        self.h.advance(130);
        self.h.render();
    }

    fn has_label(&self, text: &str) -> bool {
        self.h.a11y_dump().lines().any(|l| l.trim_start() == format!("Label {text:?}"))
    }

    fn pick(&mut self, id: u32) {
        self.h.send(Box::new(Op::Pick(id)));
        self.h.render();
    }
}

#[test]
fn typing_narrows_the_folder_after_120_ms_and_keeps_the_sort() {
    let mut w = window(&reports(), 900);
    let all = w.labels();
    assert_eq!(all.len(), 5);
    w.type_in("t");
    w.h.advance(100);
    w.h.render();
    assert_eq!(w.rows(), 5, "100 ms after the key the list is still whole");
    w.h.advance(30);
    w.h.render();
    let want: Vec<String> = all.iter().filter(|n| n.to_lowercase().contains('t')).cloned().collect();
    assert!(!want.is_empty() && want.len() < 5);
    assert_eq!(w.labels(), want, "the matches, in the order of the whole list");
    assert!(w.has_label(&format!("{} of 5 items", want.len())), "{}", w.h.a11y_dump());
}

#[test]
fn every_key_restarts_the_debounce() {
    let mut w = window(&reports(), 900);
    w.h.key("Ctrl+F");
    w.h.type_text("r");
    w.h.advance(100);
    w.h.type_text("e");
    w.h.advance(100);
    w.h.render();
    assert_eq!(w.rows(), 5, "100 ms since the last key: nothing yet");
    w.h.advance(30);
    w.h.render();
    assert_eq!(w.labels(), ["report-final-v2.pdf"]);
}

#[test]
fn the_match_ignores_case_and_accents_and_takes_a_substring() {
    let rows = [
        ("École.txt", false, 1, day(1)),
        ("cafe au lait.txt", false, 1, day(2)),
        ("Naïve.doc", false, 1, day(3)),
        ("plain.txt", false, 1, day(4)),
    ];
    let mut w = window(&rows, 900);
    w.type_in("ecole");
    w.settle_search();
    assert_eq!(w.labels(), ["École.txt"], "plain letters find the accented name");
    w.type_in("");
    w.h.key("Ctrl+A").key("Delete");
    w.h.type_text("CAFÉ AU");
    w.settle_search();
    assert_eq!(w.labels(), ["cafe au lait.txt"], "an accented, upper-case query finds the plain name");
    w.h.key("Ctrl+A").key("Delete");
    w.h.type_text("aïv");
    w.settle_search();
    assert_eq!(w.labels(), ["Naïve.doc"], "a substring from the middle of the name");
}

#[test]
fn enter_commits_at_once_and_focuses_the_first_match() {
    let mut w = window(&reports(), 900);
    w.type_in("pro");
    w.h.key("Enter");
    w.h.render();
    assert_eq!(w.labels(), ["projects"], "Enter does not wait for the debounce");
    assert!(w.in_list(), "the keyboard is in the list: {:?}", w.h.focused());
    assert_eq!(w.focused_label().as_deref(), Some("projects"));
}

#[test]
fn escape_clears_then_leaves_the_field() {
    let mut w = window(&reports(), 900);
    w.type_in("rep");
    w.settle_search();
    assert_eq!(w.rows(), 1);
    w.h.key("Esc");
    w.h.render();
    assert_eq!(w.rows(), 5, "the first Esc clears the search");
    assert_eq!(w.fs().toolbar().search().text(), "");
    assert!(w.in_field(), "and the keyboard stays in the field");
    w.h.key("Esc");
    w.h.render();
    assert!(w.in_list(), "the second Esc returns to the list");
}

#[test]
fn the_three_chords_focus_the_field() {
    for chord in ["Ctrl+F", "Ctrl+E", "F3"] {
        let mut w = window(&reports(), 900);
        assert!(!w.in_field());
        w.h.key(chord);
        w.h.render();
        assert!(w.in_field(), "{chord}");
    }
}

#[test]
fn the_search_clears_when_the_tab_navigates() {
    let mut w = window(&reports(), 900);
    w.type_in("inv");
    w.h.key("Enter");
    w.h.render();
    assert_eq!(w.labels(), ["invoices"]);
    w.h.key("Enter");
    w.pump();
    assert_eq!(w.labels(), ["a.txt"], "the folder opened, whole");
    assert_eq!(w.fs().toolbar().search().text(), "", "the field is empty again");
    assert_eq!(w.fs().tabs().active().search.text, "");
}

#[test]
fn each_tab_keeps_its_own_search() {
    let mut w = window(&reports(), 900);
    w.type_in("rep");
    w.settle_search();
    assert_eq!(w.rows(), 1);
    w.h.key("Ctrl+T");
    w.pump();
    assert_eq!(w.fs().tabs().len(), 2);
    assert_eq!(w.fs().toolbar().search().text(), "", "the new tab has none");
    w.h.key("Ctrl+1");
    w.pump();
    assert_eq!(w.fs().toolbar().search().text(), "rep", "the first tab's field comes back with its text");
    assert_eq!(w.rows(), 1, "and its list is still narrowed");
}

#[test]
fn nothing_found_says_so_and_the_button_clears_the_search() {
    let mut w = window(&reports(), 900);
    w.type_in("preventivo");
    w.settle_search();
    assert_eq!(w.rows(), 0);
    assert!(w.fs().states().shows_no_match());
    assert!(w.has_label("No item matches \u{201c}preventivo\u{201d} in this folder"), "{}", w.h.a11y_dump());
    assert!(w.h.a11y_dump().contains("Clear search"));
    // The button is the first of the state: Tab reaches it, Enter takes the search away.
    for _ in 0..40 {
        if w.h.focused().is_some_and(|n| n.owner() == states::ID_FIRST) {
            break;
        }
        w.h.key("Tab");
    }
    w.h.key("Enter");
    w.h.render();
    assert_eq!(w.rows(), 5, "the whole folder is back");
    assert_eq!(w.fs().toolbar().search().text(), "");
    assert!(!w.fs().states().shows_no_match());
}

#[test]
fn the_field_is_300_wide_then_200_then_an_icon() {
    let wide = window(&reports(), 900);
    let (r, button) = wide.fs().toolbar().search().rects();
    assert_eq!(r.w(), 300);
    assert!(button.is_empty());
    let small = window(&reports(), 899);
    assert_eq!(small.fs().toolbar().search().rects().0.w(), 200);
    let icon = window(&reports(), 699);
    let (r, button) = icon.fs().toolbar().search().rects();
    assert!(r.is_empty(), "no field");
    assert_eq!(button.w(), button.h(), "an icon-only button");
    assert_eq!(icon.fs().toolbar().search().narrow(), (true, false));
}

#[test]
fn the_icon_opens_the_field_over_the_path_until_escape() {
    let mut w = window(&reports(), 640);
    w.h.key("Ctrl+F");
    w.h.render();
    assert_eq!(w.fs().toolbar().search().narrow(), (true, true));
    assert!(w.in_field());
    assert!(w.fs().toolbar().search().rects().0.w() > 300, "over the path field");
    w.h.key("Esc");
    w.h.render();
    assert_eq!(w.fs().toolbar().search().narrow(), (true, false), "Esc closes it");
    assert!(w.in_list());
}

#[test]
fn families_narrow_the_folder_together_with_the_search() {
    let rows = [
        ("papers", true, 0, day(1)),
        ("a.png", false, 5, day(2)),
        ("b.JPG", false, 5, day(3)),
        ("c.txt", false, 5, day(4)),
        ("d.mp3", false, 5, day(5)),
        ("tool.exe", false, 5, day(6)),
        ("unknown.xyz", false, 5, day(7)),
    ];
    let mut w = window(&rows, 900);
    let item = |f: NameFamily| filter_pick::BASE + NameFamily::ALL.iter().position(|x| *x == f).unwrap() as u32;
    w.pick(item(NameFamily::Images));
    assert_eq!(w.labels(), ["a.png", "b.JPG"]);
    assert!(w.has_label("Filter: Images \u{b7} 2 of 7 items"), "{}", w.h.a11y_dump());
    w.pick(item(NameFamily::Folders));
    assert_eq!(w.labels(), ["papers", "a.png", "b.JPG"], "several at once");
    w.type_in("a");
    w.settle_search();
    assert_eq!(w.labels(), ["papers", "a.png"], "combined with the search");
    w.pick(filter_pick::SHOW_ALL);
    assert_eq!(w.rows(), 2, "Show all clears the families, the search stays");
    w.h.key("Esc");
    w.h.render();
    assert_eq!(w.rows(), 7);
    w.pick(item(NameFamily::Programs));
    assert_eq!(w.labels(), ["tool.exe"]);
    w.pick(filter_pick::SHOW_ALL);
    w.pick(item(NameFamily::Other));
    assert_eq!(w.labels(), ["unknown.xyz"]);
}

#[test]
fn a_refresh_keeps_the_list_narrowed() {
    let mut w = window(&reports(), 900);
    w.type_in("rep");
    w.settle_search();
    assert_eq!(w.rows(), 1);
    w.f.enumr.queue(&wp(ROOT), fakes::listing(&reports()));
    w.h.key("F5");
    w.pump();
    w.pump();
    assert_eq!(w.fs().toolbar().search().text(), "rep");
    assert_eq!(w.labels(), ["report-final-v2.pdf"], "the refreshed list is narrowed again");
    assert!(w.has_label("1 of 5 items"), "{}", w.h.a11y_dump());
}

#[test]
fn back_to_a_cached_folder_shows_it_whole() {
    let mut w = window(&reports(), 900);
    w.type_in("inv");
    w.h.key("Enter");
    w.h.render();
    assert_eq!(w.labels(), ["invoices"]);
    w.h.key("Enter");
    w.pump();
    assert_eq!(w.labels(), ["a.txt"]);
    w.f.enumr.queue(&wp(ROOT), fakes::listing(&reports()));
    w.h.key("Alt+Left");
    w.h.render();
    assert_eq!(w.rows(), 5, "the cached list is whole at once: {:?}", w.labels());
    w.pump();
    w.pump();
    assert_eq!(w.rows(), 5, "and after the revalidation");
    assert_eq!(w.fs().toolbar().search().text(), "");
}

/// What the filter or the search hides is not selected: the details pane, the status line and the commands follow
/// what is visible (Rename, Delete and Open never reach a hidden item).
#[test]
fn a_hidden_row_leaves_the_selection_the_pane_and_the_commands() {
    let rows = [("clip.mp4", false, 50, day(1)), ("photo.png", false, 246, day(2)), ("notes.txt", false, 6, day(3))];
    let mut w = window(&rows, 1100);
    w.fs().toolbar().force_changes(Some(true));
    let select = |w: &mut Win, name: &str| {
        w.h.key("Home");
        for _ in 0..rows.len() {
            if w.focused_label().as_deref() == Some(name) {
                break;
            }
            w.h.key("Down");
        }
        w.h.render();
        assert_eq!(w.focused_label().as_deref(), Some(name));
    };
    let selected = |w: &Win| {
        let t = &w.fs().tabs().active().table;
        t.selection().count(ListModel::len(t.model()))
    };
    let pane_title = |w: &Win| w.fs().pane().content().map(|c| c.title.clone());
    // The Images family hides the video that was selected.
    select(&mut w, "clip.mp4");
    assert_eq!(selected(&w), 1);
    assert_eq!(pane_title(&w).as_deref(), Some("clip.mp4"));
    let images = NameFamily::ALL.iter().position(|f| *f == NameFamily::Images).unwrap() as u32;
    w.pick(filter_pick::BASE + images);
    assert_eq!(w.labels(), ["photo.png"]);
    assert_eq!(selected(&w), 0, "the hidden row is not selected");
    assert_eq!(pane_title(&w).as_deref(), Some("reports"), "the pane shows the folder");
    let a = files_engine::toolmenus::avail(w.fs());
    assert!(a.rename.is_some() && a.delete.is_some() && a.cut.is_some(), "{a:?}");
    assert!(!w.h.a11y_dump().contains("1 selected"), "{}", w.h.a11y_dump());
    let before = w.f.shell.requests().len();
    w.h.key("Enter");
    w.h.render();
    let opened = w.f.shell.requests().into_iter().skip(before).any(|r| format!("{r:?}").contains("clip.mp4"));
    assert!(!opened, "Open never reaches the hidden row");
    // Show all, then the search hides the selected text file.
    w.pick(filter_pick::SHOW_ALL);
    select(&mut w, "notes.txt");
    assert_eq!(pane_title(&w).as_deref(), Some("notes.txt"));
    w.type_in("clip");
    w.settle_search();
    assert_eq!(w.labels(), ["clip.mp4"]);
    assert_eq!(selected(&w), 0, "the row the search hides is not selected");
    assert_eq!(pane_title(&w).as_deref(), Some("reports"));
    let a = files_engine::toolmenus::avail(w.fs());
    assert!(a.rename.is_some() && a.delete.is_some(), "{a:?}");
}
