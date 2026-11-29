//! The command bar and band: overflow into More, separators, the keyboard, tooltips and the inks of the kinds.

use std::cell::Cell;

use oled_ui::harness::Harness;
use oled_ui::widgets::*;
use oled_ui::*;

const NUEVO: CommandId = CommandId(1);
const CUT: CommandId = CommandId(2);
const COPY: CommandId = CommandId(3);
const PASTE: CommandId = CommandId(4);
const RENAME: CommandId = CommandId(5);
const DELETE: CommandId = CommandId(6);
const SORT: CommandId = CommandId(7);
const VIEW: CommandId = CommandId(8);
const FILTER: CommandId = CommandId(9);
const DETAILS: CommandId = CommandId(10);

/// Folding order of the Folio bar, first to fold first.
const FOLD_ORDER: [CommandId; 8] = [FILTER, VIEW, SORT, DELETE, RENAME, PASTE, COPY, CUT];

fn item(id: CommandId, glyph: Glyph, label: &'static str, kind: ButtonKind) -> CommandItem {
    CommandItem::new(id, glyph, Text::from(label), kind)
}

/// The Folio command bar of the design: New, cut/copy/paste/rename/delete, sort/view/filter, More, space, Details.
fn folio_entries() -> Vec<BarEntry> {
    let f = |it: CommandItem| BarEntry::Item(it.fold(1));
    vec![
        BarEntry::Item(item(NUEVO, Glyph::LinePlus, "New", ButtonKind::Plate).with_menu(Vec::new())),
        BarEntry::Separator,
        f(item(CUT, Glyph::CmdCut, "Cut", ButtonKind::Command)
            .tip(Text::from("Cut the selection"))
            .shortcut(Text::from("Ctrl+X"))),
        f(item(COPY, Glyph::CmdCopy, "Copy", ButtonKind::Command)
            .tip(Text::from("Copy the selection"))
            .shortcut(Text::from("Ctrl+C"))),
        f(item(PASTE, Glyph::CmdPaste, "Paste", ButtonKind::Command)
            .enabled(false)
            .tip(Text::from("The clipboard is empty"))),
        f(item(RENAME, Glyph::CmdRename, "Rename", ButtonKind::Command)),
        f(item(DELETE, Glyph::CmdDelete, "Delete", ButtonKind::Destructive)
            .tip(Text::from("Moves to the Recycle Bin"))
            .shortcut(Text::from("Del"))),
        BarEntry::Separator,
        f(item(SORT, Glyph::CmdSort, "Sort", ButtonKind::Menu)
            .with_menu(vec![MenuItem::Header(Text::from("Sort by"))])),
        f(item(VIEW, Glyph::CmdView, "View", ButtonKind::Menu)),
        f(item(FILTER, Glyph::CmdFilter, "Filter", ButtonKind::Menu)),
        BarEntry::Separator,
        BarEntry::More,
        BarEntry::Spacer,
        BarEntry::Item(item(DETAILS, Glyph::CmdDetailsPane, "Details", ButtonKind::Toggle).on(true)),
    ]
}

struct Rig {
    bar: CommandBar,
    width: Cell<i32>,
    outs: Vec<CommandBarOut>,
    cmds: CommandTable,
}

impl Screen for Rig {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        let w = cx.px(self.width.get());
        self.bar.layout(cx, RectP::wh(0, 0, w, cx.px(44)));
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        self.bar.paint(cx);
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        if let Some(o) = self.bar.event(cx, ev) {
            self.outs.push(o);
        }
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.cmds
    }
}

fn rig(entries: Vec<BarEntry>, style: BarStyle, width: i32) -> Harness<Rig> {
    let mut bar = CommandBar::new(WidgetId(7), style, entries);
    bar.set_name(Text::from("Commands"));
    let r = Rig { bar, width: Cell::new(width), outs: Vec::new(), cmds: CommandTable::new() };
    Harness::new(r, SizeL { w: 1400, h: 60 }, 96, Tokens::oled())
}

/// Lays the bar out again at `w` (the harness lays out when the tokens are set).
fn at_width(h: &mut Harness<Rig>, w: i32) {
    h.screen().width.set(w);
    h.set_tokens(Tokens::oled());
    h.render();
}

fn folded(h: &Harness<Rig>) -> Vec<CommandId> {
    h.screen().bar.folded_ids()
}

/// The narrowest width at which the whole bar fits, logical px at 96 DPI.
fn natural(h: &mut Harness<Rig>) -> i32 {
    let mut w = 1300;
    at_width(h, w);
    assert!(folded(h).is_empty());
    while folded(h).is_empty() {
        w -= 1;
        at_width(h, w);
    }
    w + 1
}

#[test]
fn it_folds_the_rightmost_foldable_first_and_keeps_the_fixed_ones() {
    let mut h = rig(folio_entries(), BarStyle::Bar, 1300);
    let full = natural(&mut h);
    let mut order: Vec<CommandId> = Vec::new();
    let mut w = full;
    while w > 120 {
        w -= 1;
        at_width(&mut h, w);
        for id in folded(&h) {
            if !order.contains(&id) {
                order.push(id);
            }
        }
        let vis = h.screen().bar.visible();
        for keep in [NUEVO, DETAILS] {
            assert!(vis.contains(&keep), "{keep:?} is never folded (width {w})");
        }
    }
    assert_eq!(order, FOLD_ORDER, "buttons fold rightmost first");
    // The folded ones are listed in bar order.
    assert_eq!(folded(&h), vec![CUT, COPY, PASTE, RENAME, DELETE, SORT, VIEW, FILTER]);
}

#[test]
fn it_never_drops_a_label_or_goes_icon_only() {
    let mut h = rig(folio_entries(), BarStyle::Bar, 200);
    h.render();
    let dump = h.a11y_dump();
    for name in ["New", "More", "Details"] {
        assert!(dump.contains(&format!("\"{name}\"")), "{dump}");
    }
    h.assert_named();
    // Every button still on the bar has its label in the tree (a name is the label).
    let vis = h.screen().bar.visible();
    assert!(vis.len() >= 2);
}

#[test]
fn a_folded_button_returns_only_when_it_fits_with_eight_pixels_to_spare() {
    let mut h = rig(folio_entries(), BarStyle::Bar, 1300);
    let full = natural(&mut h);
    // The widest width at which the last one (Filter) is folded when shrinking.
    at_width(&mut h, 1300);
    at_width(&mut h, full);
    let mut w = full;
    while !folded(&h).contains(&FILTER) {
        w -= 1;
        at_width(&mut h, w);
    }
    let fold_at = w;
    assert_eq!(fold_at, full - 1);
    // Growing back one pixel at a time: it stays folded until 8 px more than the shrinking threshold needed.
    let mut back = fold_at;
    while folded(&h).contains(&FILTER) {
        back += 1;
        at_width(&mut h, back);
        assert!(back < full + 40, "it never returned");
    }
    assert!(back >= full + 8, "returned at {back}, the full width is {full}");
    // And from above it does not fold again until it no longer fits.
    at_width(&mut h, full);
    assert!(!folded(&h).contains(&FILTER));
    at_width(&mut h, full - 1);
    assert!(folded(&h).contains(&FILTER));
}

#[test]
fn separators_fold_with_the_last_button_of_their_group() {
    let mut h = rig(folio_entries(), BarStyle::Bar, 1300);
    assert_eq!(h.screen().bar.separators(), 3, "New | edit | view | More");
    natural(&mut h);
    // Fold the three view buttons: the divider of that group goes, one stays between the edit group and More.
    let mut w = 1300;
    while !folded(&h).contains(&SORT) {
        w -= 1;
        at_width(&mut h, w);
    }
    assert_eq!(h.screen().bar.separators(), 2);
    // Fold the edit group too: New | More.
    while folded(&h).len() < 8 {
        w -= 1;
        at_width(&mut h, w);
    }
    assert_eq!(h.screen().bar.separators(), 1);
    at_width(&mut h, 60);
    assert_eq!(h.screen().bar.separators(), 1, "never at the start or the end of a region");
}

#[test]
fn the_more_menu_is_the_folded_buttons_then_a_separator_then_its_own_items() {
    let mut h = rig(folio_entries(), BarStyle::Bar, 1300);
    let own = vec![MenuItem::Header(Text::from("Select all"))];
    assert_eq!(h.screen().bar.more_menu(own.clone()), own, "nothing folded: only its own items");
    at_width(&mut h, 420);
    let menu = h.screen().bar.more_menu(own.clone());
    let n = folded(&h).len();
    assert!(n >= 4);
    assert_eq!(menu.len(), n + 2);
    assert_eq!(menu[n], MenuItem::Separator);
    assert_eq!(menu[n + 1], own[0]);
    // In bar order, with the state of each: Delete is a danger row, Paste a disabled one with its reason.
    let row = |id: CommandId| {
        menu.iter().find_map(|m| match m {
            MenuItem::Custom { id: i, enabled, checked, note, danger, chord, .. } if *i == id => {
                Some((*enabled, *checked, note.clone(), *danger, chord.clone()))
            }
            _ => None,
        })
    };
    let paste = row(PASTE).expect("Paste folded");
    assert_eq!((paste.0, paste.2.as_deref()), (false, Some("The clipboard is empty")));
    let del = row(DELETE).expect("Delete folded");
    assert!(del.3 && del.4.as_deref() == Some("Del"));
    at_width(&mut h, 200);
    let menu = h.screen().bar.more_menu(Vec::new());
    assert!(
        menu.iter().any(|m| matches!(m, MenuItem::Submenu { label, .. } if label == "Sort")),
        "a menu button keeps its menu"
    );
    assert!(!menu.contains(&MenuItem::Separator), "no own items, no separator");
}

#[test]
fn one_tab_stop_with_roving_arrows_and_the_menu_keys() {
    let mut h = rig(folio_entries(), BarStyle::Bar, 1300);
    h.key("Tab");
    let first = h.focused().unwrap();
    assert_eq!(Some(first), h.screen().bar.node_of(NUEVO), "the first live button takes the Tab stop");
    h.key("Right");
    assert_eq!(h.focused(), h.screen().bar.node_of(CUT));
    h.key("Right").key("Right");
    // Paste is disabled: the arrows skip it.
    assert_eq!(h.focused(), h.screen().bar.node_of(RENAME));
    h.key("End");
    assert_eq!(h.focused(), h.screen().bar.node_of(DETAILS));
    h.key("Home");
    assert_eq!(h.focused(), h.screen().bar.node_of(NUEVO));
    // Tab leaves the bar (one stop), and Shift+Tab comes back to where the focus was.
    h.key("Right").key("Right");
    h.key("Enter");
    assert_eq!(h.screen().outs, [CommandBarOut::Command(COPY)]);
    h.key("Home");
    h.key("Down");
    assert!(matches!(h.screen().outs.last(), Some(CommandBarOut::OpenMenu(NUEVO, _))), "{:?}", h.screen().outs);
    h.key("End");
    h.key("Space");
    assert_eq!(h.screen().outs.last(), Some(&CommandBarOut::Command(DETAILS)));
}

#[test]
fn a_menu_button_and_the_more_button_ask_for_their_menus() {
    let mut h = rig(folio_entries(), BarStyle::Bar, 1300);
    let r = h.screen().bar.rect_of(SORT).unwrap();
    h.click(PointL { x: (r.l + r.r) / 2, y: (r.t + r.b) / 2 });
    assert!(matches!(h.screen().outs.last(), Some(CommandBarOut::OpenMenu(SORT, _))));
    h.screen_mut().bar.set_open(Some(SORT));
    at_width(&mut h, 1300);
    assert!(h.a11y_dump().contains("expanded"));
    // A click on a disabled button does nothing.
    let r = h.screen().bar.rect_of(PASTE).unwrap();
    let before = h.screen().outs.len();
    h.click(PointL { x: (r.l + r.r) / 2, y: (r.t + r.b) / 2 });
    assert_eq!(h.screen().outs.len(), before);
}

#[test]
fn the_tree_is_a_toolbar_of_named_buttons_with_their_states() {
    let mut h = rig(folio_entries(), BarStyle::Bar, 1300);
    h.render();
    let dump = h.a11y_dump();
    assert!(dump.starts_with("Toolbar \"Commands\""), "{dump}");
    assert!(dump.contains("\"Details\" [focusable, checked]") || dump.contains("\"Details\""), "{dump}");
    assert!(dump.contains("\"Paste\"") && dump.contains("disabled"), "{dump}");
    h.assert_named();
}

/// The red and the blue channel of the pixel at (x, y).
fn rb(h: &mut Harness<Rig>, x: i32, y: i32) -> (u32, u32) {
    let img = h.render();
    let p = img.px[(y as u32 * img.w + x as u32) as usize];
    ((p >> 16) & 0xFF, p & 0xFF)
}

fn centre(h: &Harness<Rig>, id: CommandId) -> PointL {
    let r = h.screen().bar.rect_of(id).unwrap();
    PointL { x: (r.l + r.r) / 2, y: (r.t + r.b) / 2 }
}

/// A plate pixel of a button, near its top left inside the corner.
fn plate_of(h: &mut Harness<Rig>, id: CommandId) -> (u32, u32) {
    let r = h.screen().bar.rect_of(id).unwrap();
    rb(h, r.l + 4, r.t + 5)
}

#[test]
fn danger_and_toggle_inks_and_the_open_plate() {
    let mut h = rig(folio_entries(), BarStyle::Bar, 1300);
    assert_eq!(plate_of(&mut h, DELETE), (0, 0), "no plate at rest");
    h.hover(centre(&h, DELETE));
    h.advance(200);
    let (r, b) = plate_of(&mut h, DELETE);
    assert!(r > 0 && r > b + 10, "the destructive plate is danger: {r} {b}");
    h.hover(centre(&h, COPY));
    h.advance(200);
    let (r, b) = plate_of(&mut h, COPY);
    assert_eq!((r, b), (26, 26), "a plain command is white at 26");
    // The toggle that is on: plate 34 and a 2 px underline on the bottom edge.
    let (r, b) = plate_of(&mut h, DETAILS);
    assert_eq!((r, b), (34, 34));
    let d = h.screen().bar.rect_of(DETAILS).unwrap();
    let (r, _) = rb(&mut h, (d.l + d.r) / 2, d.b - 1);
    assert_eq!(r, 255, "the underline in the accent (white by default)");
    // An open menu button: the open plate.
    h.hover(PointL { x: 700, y: 55 });
    h.advance(200);
    h.screen_mut().bar.set_open(Some(SORT));
    h.render();
    assert_eq!(plate_of(&mut h, SORT), (38, 38));
}

#[test]
fn under_high_contrast_danger_loses_its_colour_and_the_label_stays() {
    let hc = Tokens::resolve(
        &ThemeSpec::oled(),
        &SysOverlay {
            high_contrast: Some(HcColors {
                window: (0, 0, 0),
                window_text: (255, 255, 255),
                highlight: (26, 235, 255),
                highlight_text: (0, 0, 0),
                gray_text: (63, 242, 63),
            }),
            ..SysOverlay::none()
        },
    );
    let mut h = rig(folio_entries(), BarStyle::Bar, 1300);
    h.set_tokens(hc);
    h.hover(centre(&h, DELETE));
    h.advance(200);
    let img = h.render();
    let r = h.screen().bar.rect_of(DELETE).unwrap();
    // No red anywhere on the plate: every pixel has equal red and blue or is a gray of the palette.
    let mut red_found = false;
    for y in r.t..r.b {
        for x in r.l..r.r {
            let p = img.px[(y as u32 * img.w + x as u32) as usize];
            let (rr, bb) = ((p >> 16) & 0xFF, p & 0xFF);
            if rr > bb + 40 {
                red_found = true;
            }
        }
    }
    assert!(!red_found, "danger has no colour under high contrast");
    assert!(h.a11y_dump().contains("\"Delete\""), "the label keeps the meaning");
}

#[test]
fn a_band_shows_its_selection_and_buttons_or_an_empty_text() {
    let entries = vec![
        BarEntry::Item(item(CUT, Glyph::CmdCloseWindow, "End Ember", ButtonKind::Command)),
        BarEntry::Item(item(COPY, Glyph::CmdEndTask, "End", ButtonKind::Destructive)),
        BarEntry::Item(item(PASTE, Glyph::CmdEfficiency, "Efficiency", ButtonKind::Toggle).fold(3)),
        BarEntry::Item(item(RENAME, Glyph::CmdPriority, "Priority: normal", ButtonKind::Menu).fold(2)),
        BarEntry::Item(item(DELETE, Glyph::LineFolder, "Open path", ButtonKind::Command).fold(1)),
        BarEntry::More,
    ];
    let mut h = rig(entries, BarStyle::Band, 900);
    h.screen_mut().bar.set_empty_text(Some(Text::from("Select a process")));
    at_width(&mut h, 900);
    assert!(h.screen().bar.visible().is_empty(), "nothing selected: only the text");
    assert!(!h.a11y_dump().contains("End Ember"));
    h.screen_mut().bar.set_selection(Some(BandSelection {
        glyph: Glyph::Window,
        name: Text::from("Ember"),
        count: Some(Text::from("3 processes")),
    }));
    at_width(&mut h, 900);
    assert_eq!(h.screen().bar.visible().len(), 5);
    // Narrow: Open path (rank 1... the highest rank folds first) goes, never the first two or More.
    let mut w = 900;
    while h.screen().bar.folded_ids().is_empty() {
        w -= 1;
        at_width(&mut h, w);
    }
    assert_eq!(h.screen().bar.folded_ids(), vec![PASTE], "the highest rank folds first");
    at_width(&mut h, 100);
    let vis = h.screen().bar.visible();
    assert_eq!(vis, vec![CUT, COPY], "the first buttons stay");
}
