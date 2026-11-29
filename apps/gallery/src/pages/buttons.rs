//! The buttons page (K1a.6): the states a static page can show of Button, IconButton and TextLabel. Hover, press and focus
//! need the pointer and the keyboard: the kit's widget tests drive them through the Harness and sample their pixels.

use super::{s, Page};
use oled_ui::command::CommandTable;
use oled_ui::cx::{EventCx, LayoutCx, PaintCx};
use oled_ui::event::{Event, Reply};
use oled_ui::geom::{RectP, SizeL, SizeP};
use oled_ui::model::FgRole;
use oled_ui::node::{Text, WidgetId};
use oled_ui::screen::{Screen, Widget};
use oled_ui::strings::UiLang;
use oled_ui::theme::TypeRole;
use oled_ui::widgets::{Button, ButtonKind, ButtonShow, IconButton, TextLabel, TextLink};
use oled_ui::Glyph;

const SIZE: SizeL = SizeL { w: 800, h: 760 };

/// A widget and where it goes, logical px.
struct Placed {
    w: Box<dyn Widget<Out = ()>>,
    rect: (i32, i32, i32, i32),
}

/// Adapts a widget with another output to Out = (): the page ignores what the widgets say.
struct Silent<W: Widget>(W);

impl<W: Widget> Widget for Silent<W> {
    type Out = ();

    fn layout(&mut self, cx: &mut LayoutCx, rect: RectP) {
        self.0.layout(cx, rect);
    }

    fn paint(&self, cx: &mut PaintCx) {
        self.0.paint(cx);
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Option<()> {
        self.0.event(cx, ev).map(|_| ())
    }
}

struct Buttons {
    items: Vec<Placed>,
    commands: CommandTable,
}

impl Buttons {
    fn add<W: Widget + 'static>(&mut self, w: W, rect: (i32, i32, i32, i32)) {
        self.items.push(Placed { w: Box::new(Silent(w)), rect });
    }
}

impl Screen for Buttons {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        for p in &mut self.items {
            let (x, y, w, h) = p.rect;
            p.w.layout(cx, RectP::wh(cx.px(x), cx.px(y), cx.px(w), cx.px(h)));
        }
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        for p in &self.items {
            p.w.paint(cx);
        }
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        for p in &mut self.items {
            p.w.event(cx, ev);
        }
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.commands
    }
}

fn heading(id: u32, text: Text, y: i32) -> (TextLabel, (i32, i32, i32, i32)) {
    (TextLabel::new(WidgetId(id), text, TypeRole::Section, FgRole::Secondary), (16, y, 300, 18))
}

/// Where the older sections start, logical px: the kind-by-state grid comes first.
const OLD_Y: i32 = 408;

/// One row of the grid: a kind, its label and glyph, and whether it carries a chevron.
struct Row {
    kind: ButtonKind,
    name: (&'static str, &'static str),
    label: (&'static str, &'static str),
    glyph: Option<Glyph>,
    chevron: bool,
}

const ROWS: [Row; 8] = [
    Row {
        kind: ButtonKind::Primary,
        name: ("Primary", "Primario"),
        label: ("Open", "Apri"),
        glyph: None,
        chevron: false,
    },
    Row {
        kind: ButtonKind::Dialog,
        name: ("Dialog", "Dialogo"),
        label: ("Cancel", "Annulla"),
        glyph: None,
        chevron: false,
    },
    Row {
        kind: ButtonKind::Plate,
        name: ("Plate", "Piastra"),
        label: ("Run", "Esegui"),
        glyph: Some(Glyph::LinePlus),
        chevron: false,
    },
    Row {
        kind: ButtonKind::Plate,
        name: ("Plate menu", "Piastra menu"),
        label: ("New", "Nuovo"),
        glyph: Some(Glyph::LinePlus),
        chevron: true,
    },
    Row {
        kind: ButtonKind::Command,
        name: ("Command", "Comando"),
        label: ("Copy", "Copia"),
        glyph: Some(Glyph::CmdCopy),
        chevron: false,
    },
    Row {
        kind: ButtonKind::Menu,
        name: ("Menu", "Menu"),
        label: ("Sort", "Ordina"),
        glyph: Some(Glyph::CmdSort),
        chevron: true,
    },
    Row {
        kind: ButtonKind::Destructive,
        name: ("Destructive", "Distruttivo"),
        label: ("Delete", "Elimina"),
        glyph: Some(Glyph::CmdDelete),
        chevron: false,
    },
    Row {
        kind: ButtonKind::Toggle,
        name: ("Toggle", "Interruttore"),
        label: ("Details", "Dettagli"),
        glyph: Some(Glyph::CmdDetailsPane),
        chevron: false,
    },
];

/// The columns of the grid: a name and what each kind does in it (None: the kind has no such state).
const STATES: [(&str, &str); 6] = [
    ("Rest", "Normale"),
    ("Hover", "Sopra"),
    ("Pressed", "Premuto"),
    ("On / open", "Acceso / aperto"),
    ("Focus", "Fuoco"),
    ("Disabled", "Non disponibile"),
];

/// The page: every kind of button in every state, then the older sections.
pub fn page(lang: UiLang) -> Option<Page> {
    let mut b = Buttons { items: Vec::new(), commands: CommandTable::new() };
    let mut id = 0;
    let mut next = || {
        id += 1;
        WidgetId(id)
    };
    // The grid: a caption per column, a name per row, a button per state.
    for (c, (en, it)) in STATES.into_iter().enumerate() {
        let r = (112 + 112 * c as i32, 12, 108, 18);
        b.add(TextLabel::new(next(), s(lang, en, it), TypeRole::Caption, FgRole::Tertiary), r);
    }
    for (row, spec) in ROWS.iter().enumerate() {
        let y = 36 + 46 * row as i32;
        b.add(
            TextLabel::new(next(), s(lang, spec.name.0, spec.name.1), TypeRole::Caption, FgRole::Secondary),
            (16, y + 7, 92, 18),
        );
        for c in 0..STATES.len() {
            let menu_like = spec.chevron;
            let shown = match c {
                1 => Some(ButtonShow::Hover),
                2 => Some(ButtonShow::Pressed),
                3 if menu_like => Some(ButtonShow::Open),
                4 => Some(ButtonShow::Focus),
                _ => None,
            };
            // "On / open" exists for menus (open) and the toggle (on) only.
            if c == 3 && !menu_like && spec.kind != ButtonKind::Toggle {
                continue;
            }
            let mut btn = Button::new(next(), s(lang, spec.label.0, spec.label.1), spec.kind);
            if let Some(g) = spec.glyph {
                btn = btn.with_glyph(g);
            }
            if spec.chevron && spec.kind != ButtonKind::Menu {
                btn = btn.with_chevron();
            }
            if let Some(show) = shown {
                btn.show(show);
            }
            if c == 3 && spec.kind == ButtonKind::Toggle {
                btn.set_on(true);
            }
            btn.set_enabled(c != 5);
            b.add(btn, (112 + 112 * c as i32, y, 104, 32));
        }
    }
    for (kind, title, y) in [
        (ButtonKind::Secondary, s(lang, "Secondary", "Secondario"), OLD_Y),
        (ButtonKind::Primary, s(lang, "Primary", "Primario"), OLD_Y + 72),
    ] {
        let (h, r) = heading(next().0, title, y);
        b.add(h, r);
        let states = [
            (s(lang, "Rest", "Normale"), true, false),
            (s(lang, "Disabled", "Disattivato"), false, false),
            (s(lang, "Busy", "Occupato"), true, true),
        ];
        for (i, (label, enabled, busy)) in states.into_iter().enumerate() {
            let mut btn = Button::new(next(), label, kind);
            btn.set_enabled(enabled);
            btn.set_busy(busy);
            b.add(btn, (16 + 112 * i as i32, y + 24, 104, 28));
        }
    }
    let (h, r) = heading(next().0, s(lang, "Icon buttons", "Pulsanti icona"), OLD_Y + 144);
    b.add(h, r);
    let icons = [
        (Glyph::ChevronLeft, None, true, "Back", "Indietro"),
        (Glyph::Pin, Some(true), true, "Pinned", "Fissato"),
        (Glyph::Pin, Some(false), true, "Pin", "Fissa"),
        (Glyph::Search, None, true, "Search", "Cerca"),
        (Glyph::More, None, true, "More", "Altro"),
        (Glyph::Gear, None, false, "Settings", "Impostazioni"),
    ];
    for (i, (glyph, toggled, enabled, en, it)) in icons.into_iter().enumerate() {
        let mut ib = IconButton::new(next(), glyph, s(lang, en, it));
        ib.set_toggled(toggled);
        ib.set_enabled(enabled);
        b.add(ib, (16 + 40 * i as i32, OLD_Y + 168, 28, 28));
    }
    let (h, r) = heading(next().0, s(lang, "Text link", "Collegamento"), OLD_Y + 216);
    b.add(h, r);
    for (i, show) in
        [ButtonShow::Live, ButtonShow::Hover, ButtonShow::Pressed, ButtonShow::Focus].into_iter().enumerate()
    {
        let mut l = TextLink::new(next(), s(lang, "Show the row", "Mostra la riga"));
        l.show(show);
        b.add(l, (16 + 140 * i as i32, OLD_Y + 242, 120, 20));
    }
    let (h, r) = heading(next().0, s(lang, "Text", "Testo"), OLD_Y + 276);
    b.add(h, r);
    let roles = [
        (FgRole::Primary, "Primary text", "Testo primario"),
        (FgRole::Hot, "Hot text", "Testo evidenziato"),
        (FgRole::Secondary, "Secondary text", "Testo secondario"),
        (FgRole::Tertiary, "Tertiary text", "Testo terziario"),
        (FgRole::Disabled, "Disabled text", "Testo disattivato"),
        (FgRole::Attention, "Attention", "Attenzione"),
        (FgRole::Danger, "Danger", "Pericolo"),
    ];
    for (i, (role, en, it)) in roles.into_iter().enumerate() {
        let (col, row) = (i as i32 / 4, i as i32 % 4);
        b.add(
            TextLabel::new(next(), s(lang, en, it), TypeRole::Body, role),
            (16 + 232 * col, OLD_Y + 300 + 22 * row, 216, 18),
        );
    }
    Some(Page { name: "buttons", size: SIZE, states: 1, screen: Box::new(b) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use oled_ui::harness::Harness;
    use oled_ui::strings::Lang;
    use oled_ui::theme::Tokens;

    #[test]
    fn the_page_names_its_interactive_nodes_in_both_languages() {
        for (lang, l) in [(UiLang::EN, Lang::En), (UiLang::IT, Lang::It)] {
            let p = page(lang).unwrap();
            let h = Harness::new(p.screen, p.size, 96, Tokens::oled()).lang(l);
            h.assert_named();
            let dump = h.a11y_dump();
            assert!(
                dump.contains(if lang.italian {
                    "\"Occupato\" [focusable, busy]"
                } else {
                    "\"Busy\" [focusable, busy]"
                }),
                "{dump}"
            );
            assert!(dump.contains("[focusable, disabled]") || dump.contains("[disabled]"), "{dump}");
        }
    }

    #[test]
    fn the_page_has_ink_in_every_section() {
        let p = page(UiLang::EN).unwrap();
        let mut h = Harness::new(p.screen, p.size, 96, Tokens::oled());
        let img = h.render();
        for (y0, y1) in [
            (12, 60),
            (100, 148),
            (240, 290),
            (OLD_Y, OLD_Y + 60),
            (OLD_Y + 72, OLD_Y + 132),
            (OLD_Y + 144, OLD_Y + 200),
            (OLD_Y + 216, OLD_Y + 270),
            (OLD_Y + 276, OLD_Y + 390),
        ] {
            let band = img.crop(RectP::wh(0, y0, 800, y1 - y0));
            assert!(band.px.iter().any(|px| px & 0xFF != 0), "nothing drawn between {y0} and {y1}");
        }
    }
}
