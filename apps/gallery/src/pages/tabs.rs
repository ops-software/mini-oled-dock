//! The tabs page (K3.1): the tab strip at rest (one selected, one long label trimmed), with a busy and an error tab, and
//! overflowing into a scroll with the "+" button pinned at the end; then the same in the click look, with art, a tab under
//! the pointer and a strip of icon-less tabs.

use super::{s, Page};
use oled_ui::art::{compose, Art};
use oled_ui::command::CommandTable;
use oled_ui::cx::{EventCx, LayoutCx, PaintCx};
use oled_ui::event::{Event, Reply};
use oled_ui::geom::{RectP, SizeL, SizeP};
use oled_ui::node::{Text, WidgetId};
use oled_ui::screen::{Screen, Widget};
use oled_ui::strings::UiLang;
use oled_ui::widgets::{TabSpec, TabStrip};
use std::rc::Rc;

const SIZE: SizeL = SizeL { w: 960, h: 400 };
const STRIP_H: i32 = 40;

struct Strips {
    strips: Vec<TabStrip>,
    commands: CommandTable,
}

impl Screen for Strips {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        for (i, t) in self.strips.iter_mut().enumerate() {
            t.layout(cx, RectP::wh(0, cx.px(8 + (STRIP_H + 8) * i as i32), avail.w, cx.px(STRIP_H)));
        }
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        for t in &self.strips {
            t.paint(cx);
        }
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        for t in &mut self.strips {
            t.event(cx, ev);
        }
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.commands
    }
}

fn tab(key: u64, label: Text, busy: bool, error: bool) -> TabSpec {
    TabSpec { key, label, tip: None, icon: None, busy, error }
}

/// A tab carrying colour art (composed at 64 px, drawn down to 16 logical px).
fn art_tab(key: u64, label: Text, art: Art) -> TabSpec {
    TabSpec { icon: Some(Rc::new(compose(art, 64, None))), ..tab(key, label, false, false) }
}

/// The page: three strips in the default look, four in the click look.
pub fn page(lang: UiLang) -> Option<Page> {
    let rest = vec![
        tab(1, s(lang, "Documents", "Documenti"), false, false),
        tab(2, s(lang, "Pictures", "Immagini"), false, false),
        tab(
            3,
            s(lang, "A folder with a name too long to fit its tab", "Una cartella con un nome troppo lungo"),
            false,
            false,
        ),
        tab(4, s(lang, "Downloads", "Scaricati"), false, false),
    ];
    let states = vec![
        tab(1, s(lang, "Archive", "Archivio"), false, false),
        tab(2, s(lang, "Loading", "In caricamento"), true, false),
        tab(3, s(lang, "Unavailable", "Non disponibile"), false, true),
    ];
    let many: Vec<TabSpec> =
        (1..=14u64).map(|k| tab(k, s(lang, "Project folder", "Cartella progetto"), false, false)).collect();
    let click = |lang: UiLang| {
        vec![
            art_tab(1, s(lang, "Documents", "Documenti"), Art::Documents),
            art_tab(2, s(lang, "Projects 2026", "Progetti 2026"), Art::Folder),
            art_tab(
                3,
                s(lang, "A folder with a name too long to fit its tab", "Una cartella con un nome troppo lungo"),
                Art::Folder,
            ),
            art_tab(4, s(lang, "Downloads", "Scaricati"), Art::Downloads),
        ]
    };
    let mut hot = TabStrip::new(WidgetId(5)).with_click_look().with_tabs(click(lang), 2);
    hot.preview_hot_tab(Some(0));
    let mut busy = click(lang);
    busy[0].busy = true;
    busy[3].error = true;
    let plain: Vec<TabSpec> =
        (1..=14u64).map(|k| art_tab(k, s(lang, "Project folder", "Cartella progetto"), Art::Folder)).collect();
    let strips = vec![
        TabStrip::new(WidgetId(1)).with_tabs(rest, 1),
        TabStrip::new(WidgetId(2)).with_tabs(states, 2),
        TabStrip::new(WidgetId(3)).with_tabs(many, 14),
        TabStrip::new(WidgetId(4)).with_click_look().with_tabs(click(lang), 2),
        hot,
        TabStrip::new(WidgetId(6)).with_click_look().with_tabs(busy, 3),
        TabStrip::new(WidgetId(7)).with_click_look().with_tabs(plain, 14),
    ];
    Some(Page {
        name: "tabs",
        size: SIZE,
        states: 1,
        screen: Box::new(Strips { strips, commands: CommandTable::new() }),
    })
}
