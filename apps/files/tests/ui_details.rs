//! The details pane: its facts in both languages, the Windows icon asked at 48 logical px and never enlarged, the
//! switch (saved choice, hidden by itself in a narrow window) and the keyboard.

mod common;

use std::rc::Rc;

use files_engine::details_pane::{Buttons, ICON_PX};
use files_engine::fakes::Fakes;
use files_engine::format::Fmt;
use files_engine::options::FilesOptions;
use files_engine::preview::fixtures::{self, settle, ROOT};
use files_engine::shell_client::ShellReply;
use files_engine::window::FilesScreen;
use oled_trust::frame::files::{ItemRef, Pixels, ShellEvt, ShellReq, Verb};
use oled_ui::harness::Harness;
use oled_ui::{PointL, SizeL, Tokens, UiLang};

const WIDE: SizeL = SizeL { w: 1280, h: 720 };

/// Rows of fixtures::documents(): 0 invoices, 1 link-to-projects, 2 projects, 3 contract..., 4 notes.txt, 5 photos-raw.zip,
/// 6 report-final-v2.pdf, 7 report-final-v3.pdf, 8 setup-tool-1.4.2.exe.
fn window(lang: UiLang, size: SizeL, dpi: u32, opts: Option<FilesOptions>) -> (Fakes, Harness<FilesScreen>) {
    let f = Fakes::new();
    if let Some(o) = opts {
        f.options.set(o);
    }
    f.enumr.queue(&fixtures::wp(ROOT), fixtures::documents());
    let fmt = if lang == UiLang::IT { Fmt::fixed_it() } else { Fmt::fixed_en() };
    let s = fixtures::open(&f, fmt, ROOT);
    let mut h = Harness::new(s, size, dpi, Tokens::oled()).lang(if lang == UiLang::IT {
        oled_ui::Lang::It
    } else {
        oled_ui::Lang::En
    });
    settle(&mut h, &f);
    (f, h)
}

fn pick(h: &mut Harness<FilesScreen>, n: usize) {
    h.key("Home");
    for _ in 0..n {
        h.key("Down");
    }
    h.render();
}

fn facts(h: &Harness<FilesScreen>) -> Vec<(String, String)> {
    h.screen().pane().content().expect("the pane is on").facts.clone()
}

fn icon_reqs(f: &Fakes) -> Vec<(oled_trust::frame::files::ReqId, oled_trust::frame::files::Gen, Vec<ItemRef>, u16)> {
    f.shell
        .requests()
        .into_iter()
        .filter_map(|r| match r {
            ShellReq::Icons { req, gen, items, px } => Some((req, gen, items, px)),
            _ => None,
        })
        .collect()
}

fn square(side: u16) -> Pixels {
    let n = usize::from(side) * usize::from(side);
    Pixels { w: side, h: side, bgra: vec![200u8; n * 4].into_boxed_slice() }
}

#[test]
fn a_file_shows_its_facts_in_english_and_italian() {
    let (_f, mut h) = window(UiLang::EN, WIDE, 96, None);
    pick(&mut h, 7);
    let c = h.screen().pane().content().expect("on at 1280").clone();
    assert_eq!((c.title.as_str(), c.buttons), ("report-final-v3.pdf", Buttons::File));
    let keys: Vec<&str> = c.facts.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(keys, ["Size", "Last modified", "Created", "Folder", "Attributes"]);
    assert_eq!((c.facts[3].1.as_str(), c.facts[4].1.as_str()), ("documents", "None"));
    let (_f, mut h) = window(UiLang::IT, WIDE, 96, None);
    pick(&mut h, 7);
    let keys: Vec<String> = facts(&h).into_iter().map(|r| r.0).collect();
    assert_eq!(keys, ["Dimensione", "Ultima modifica", "Creato", "Cartella", "Attributi"]);
    assert_eq!(facts(&h)[4].1, "Nessuno");
}

#[test]
fn a_folder_nothing_and_several_items() {
    let (_f, mut h) = window(UiLang::IT, WIDE, 96, None);
    pick(&mut h, 2);
    let c = h.screen().pane().content().unwrap().clone();
    assert_eq!((c.title.as_str(), c.kind.as_str(), c.buttons), ("projects", "Cartella", Buttons::Folder));
    h.key("Ctrl+Shift+A");
    h.render();
    let c = h.screen().pane().content().unwrap().clone();
    assert_eq!((c.title.as_str(), c.buttons), ("documents", Buttons::None), "the open folder itself");
    assert_eq!(c.facts[0], ("Elementi".to_string(), "9".to_string()));
    pick(&mut h, 2);
    h.key("Shift+Down").key("Shift+Down");
    h.render();
    let c = h.screen().pane().content().unwrap().clone();
    assert_eq!(c.title, "3 elementi selezionati");
    assert!(c.facts[0].1.ends_with(", più 1 cartella"), "{:?}", c.facts);
    assert_eq!(c.facts[1].0, "Tipi");
    assert_eq!(c.buttons, Buttons::None);
}

#[test]
fn a_program_asks_for_its_icon_at_48_logical_px_and_never_draws_it_larger() {
    // (dpi, side the host answers with as a share of the asked size, side drawn as a share).
    for (dpi, want) in [(96u32, 48u16), (144, 72), (192, 96)] {
        for (got, drawn) in [(want * 2, want), (want, want), (want / 2, want / 2)] {
            let (f, mut h) = window(UiLang::EN, WIDE, dpi, None);
            let shared = Rc::clone(h.screen().shared());
            shared.first_frame_done.set(true);
            shared.host_warm.set(true);
            pick(&mut h, 8);
            h.key("Up").key("Down");
            let path = ItemRef::Path(fixtures::wp(&format!(r"{ROOT}\setup-tool-1.4.2.exe")));
            let asked: Vec<_> = icon_reqs(&f).into_iter().filter(|r| r.2 == [path.clone()] && r.3 == want).collect();
            assert_eq!(asked.len(), 1, "one request for the pane at {want} px: {:?}", icon_reqs(&f));
            assert_eq!(i32::from(want), (ICON_PX * dpi as i32 + 48) / 96, "48 logical px exactly");
            let (req, gen, ..) = asked[0].clone();
            f.shell.reply(ShellReply::Evt(ShellEvt::Icon { req, gen, index: 0, px: square(got) }));
            f.pump(&mut h, 1);
            h.render();
            assert_eq!(h.screen().pane().icon_side(), u32::from(drawn), "dpi {dpi}: came {got}, drawn {drawn}");
            h.key("Up").key("Down");
            let again = icon_reqs(&f).into_iter().filter(|r| r.2 == [path.clone()] && r.3 == want).count();
            assert_eq!(again, 1, "asked once per item");
        }
    }
}

#[test]
fn the_pane_is_a_saved_choice_and_hides_by_itself_in_a_narrow_window() {
    let (f, mut h) = window(UiLang::EN, WIDE, 96, None);
    assert!(h.screen().pane().shown());
    h.key("Alt+Shift+P");
    h.render();
    assert!(!h.screen().pane().shown(), "switched off");
    assert!(!f.options.modifications().last().expect("saved").details_pane);
    h.key("Alt+Shift+P");
    h.render();
    assert!(h.screen().pane().shown());
    assert!(f.options.modifications().last().unwrap().details_pane);
    // 959 logical px: hidden, the saved choice is untouched.
    let (f, mut h) = window(UiLang::EN, SizeL { w: 959, h: 600 }, 96, None);
    pick(&mut h, 1);
    assert!(!h.screen().pane().shown());
    assert!(h.screen().shared().opts.borrow().details_pane, "the saved choice stays on");
    assert!(f.options.modifications().is_empty());
    let (_f, h) = window(UiLang::EN, SizeL { w: 960, h: 600 }, 96, None);
    assert!(h.screen().pane().shown(), "960 is wide enough");
    let (_f, h) = window(UiLang::EN, WIDE, 96, Some(FilesOptions { details_pane: false, ..FilesOptions::default() }));
    assert!(!h.screen().pane().shown(), "saved off");
}

#[test]
fn f6_reaches_the_pane_and_its_buttons_open() {
    let (f, mut h) = window(UiLang::EN, WIDE, 96, None);
    pick(&mut h, 4);
    h.key("F6");
    h.render();
    assert_eq!(h.focused(), h.screen().pane().focus_node(), "F6 from the list goes to the pane");
    h.key("Enter");
    let execs: Vec<_> = f
        .shell
        .requests()
        .into_iter()
        .filter_map(|r| match r {
            ShellReq::Exec { verb, items, .. } => Some((verb, items)),
            _ => None,
        })
        .collect();
    assert_eq!(execs.len(), 1, "{execs:?}");
    assert_eq!(execs[0].0, Verb::Open);
    // Open with is the system's own choice.
    let (_, second) = h.screen().pane().button_rects();
    h.click(PointL { x: (second.l + second.r) / 2, y: (second.t + second.b) / 2 });
    let verbs: Vec<Verb> = f
        .shell
        .requests()
        .into_iter()
        .filter_map(|r| match r {
            ShellReq::Exec { verb, .. } => Some(verb),
            _ => None,
        })
        .collect();
    assert_eq!(verbs, [Verb::Open, Verb::OpenWith]);
}

#[test]
fn the_details_button_is_on_while_the_pane_shows() {
    let (_f, h) = window(UiLang::EN, WIDE, 96, None);
    let dump = h.a11y_dump();
    assert!(dump.contains("Details"), "{dump}");
    let id = oled_ui::CommandId(files_engine::keys::Cmd::DetailsPane as u32);
    let r = h.screen().toolbar().bar().rect_of(id).expect("never folded");
    assert!(r.l > WIDE.w / 2, "at the right end of the bar: {r:?}");
}
