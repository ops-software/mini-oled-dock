//! The left bar: the collapse button, one entry for each built page and the Settings entry at the foot, with a separator on
//! its right. 184 px wide with the names, 48 collapsed to the icons.

use oled_ui::widgets::icon_button::IconSize;
use oled_ui::widgets::sidebar::{NavEntry, NavLook, RAIL_STYLE};
use oled_ui::widgets::{ButtonOut, IconButton, SidebarItem, SidebarList, SidebarOut};
use oled_ui::{Chord, Event, EventCx, Glyph, LayoutCx, NodeId, PaintCx, RectP, UiLang, Widget, WidgetId};

use super::commands::{MORE, RAIL_TOGGLE};
use super::pages;
use crate::model::view::Page;
use crate::strings::{k, t};

/// The bar's list of entries and its collapse button.
pub const RAIL: WidgetId = WidgetId(0x10);
pub const RAIL_TOGGLE_BUTTON: WidgetId = WidgetId(0x11);

/// The bar's widths and the window width under which it collapses by itself, logical px.
pub const WIDTH: i32 = 184;
pub const WIDTH_COLLAPSED: i32 = 48;
pub const AUTO_COLLAPSE_BELOW: i32 = 760;

/// The padding at the top, the button's side and the gap under it, logical px; the foot sits 8 above the bottom.
const PAD_TOP: i32 = 6;
const BUTTON: i32 = 32;
const GAP: i32 = 8;
const FOOT: i32 = 8;

/// The key of the Settings entry; a page's key is its place in the registry plus one.
pub const KEY_SETTINGS: u64 = 100;

/// What the bar tells the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailOut {
    Page(Page),
    Settings,
    Toggle,
}

/// Whether the bar is collapsed in a window `window_w` physical px wide: by the saved choice, or because the window is
/// narrower than 760 logical px (`px` converts).
pub fn collapsed(saved_icons: bool, window_w: i32, px: impl Fn(i32) -> i32) -> bool {
    saved_icons || window_w < px(AUTO_COLLAPSE_BELOW)
}

/// The width of the bar, physical px.
pub fn width(collapsed: bool, px: impl Fn(i32) -> i32) -> i32 {
    px(if collapsed { WIDTH_COLLAPSED } else { WIDTH })
}

fn key_of(page: Page) -> u64 {
    pages::REGISTRY.iter().position(|e| e.page == page).map_or(1, |i| i as u64 + 1)
}

fn page_of(key: u64) -> Option<Page> {
    pages::REGISTRY.get((key as usize).checked_sub(1)?).filter(|e| e.built).map(|e| e.page)
}

/// "Name  Ctrl+2".
fn tip(name: &str, chord: Option<Chord>, lang: UiLang) -> String {
    match chord {
        Some(c) => format!("{name}  {}", c.label(lang)),
        None => name.to_string(),
    }
}

pub struct Rail {
    list: SidebarList,
    toggle: IconButton,
    rect: RectP,
    /// What the list and the button were built for.
    built: Option<(UiLang, bool)>,
    page: Page,
}

impl Default for Rail {
    fn default() -> Rail {
        Rail {
            list: SidebarList::new(RAIL, RAIL_STYLE),
            toggle: IconButton::new(RAIL_TOGGLE_BUTTON, Glyph::RailCollapse, "".into()),
            rect: RectP::EMPTY,
            built: None,
            page: Page::default(),
        }
    }
}

impl Rail {
    fn build(&mut self, lang: UiLang, collapsed: bool, chord_of: &dyn Fn(oled_ui::CommandId) -> Option<Chord>) {
        self.built = Some((lang, collapsed));
        let mut items = Vec::new();
        let mut list = SidebarList::new(RAIL, RAIL_STYLE).with_look(NavLook::Rail { collapsed });
        for e in pages::REGISTRY.iter().filter(|e| e.built) {
            let key = key_of(e.page);
            let label = t(lang, e.name);
            items.push(SidebarItem {
                key,
                label: label.clone(),
                glyph: Some(e.glyph),
                icon: None,
                depth: 0,
                expandable: false,
                expanded: false,
                section: false,
                trailing: None,
                disabled: false,
                busy: false,
            });
            let chord = e.command.and_then(chord_of);
            list.set_entry(key, NavEntry { tip: Some(tip(&label, chord, lang).into()), ..NavEntry::default() });
        }
        let label = t(lang, k::TASKS_RAIL_SETTINGS);
        items.push(SidebarItem {
            key: KEY_SETTINGS,
            label: label.clone(),
            glyph: Some(Glyph::PageSettings),
            icon: None,
            depth: 0,
            expandable: false,
            expanded: false,
            section: false,
            trailing: None,
            disabled: false,
            busy: false,
        });
        list.set_entry(
            KEY_SETTINGS,
            NavEntry { tip: Some(tip(&label, chord_of(MORE), lang).into()), foot: true, ..NavEntry::default() },
        );
        self.list = list.with_items(items);
        let name = t(lang, if collapsed { k::TASKS_RAIL_EXPAND } else { k::TASKS_RAIL_COLLAPSE });
        let mut toggle =
            IconButton::new(RAIL_TOGGLE_BUTTON, Glyph::RailCollapse, tip(&name, chord_of(RAIL_TOGGLE), lang).into());
        toggle.set_size(IconSize::Large);
        self.toggle = toggle;
    }

    /// Lays the bar out in `rect`. `chord_of` gives the chord of a command for the tips.
    pub fn layout(
        &mut self,
        cx: &mut LayoutCx,
        rect: RectP,
        collapsed: bool,
        page: Page,
        chord_of: &dyn Fn(oled_ui::CommandId) -> Option<Chord>,
    ) {
        self.rect = rect;
        self.page = page;
        if self.built != Some((cx.lang(), collapsed)) {
            self.build(cx.lang(), collapsed, chord_of);
        }
        self.list.set_current(Some(key_of(page)));
        let side = cx.px(BUTTON);
        let x = rect.l + cx.px(8);
        self.toggle.layout(cx, RectP::wh(x, rect.t + cx.px(PAD_TOP), side, side));
        let top = rect.t + cx.px(PAD_TOP) + side + cx.px(GAP);
        let sep = cx.px(1).max(1);
        self.list.layout(cx, RectP { l: rect.l, t: top, r: rect.r - sep, b: (rect.b - cx.px(FOOT)).max(top) });
    }

    /// The Settings entry's plate (physical px), where its menu opens above.
    pub fn settings_rect(&self) -> RectP {
        self.list.entry_rect(KEY_SETTINGS).unwrap_or(self.rect)
    }

    /// The node an F6 into the bar lands on: the current page's entry.
    pub fn focus_node(&self) -> NodeId {
        NodeId::new(RAIL, key_slot(self.page))
    }

    pub fn paint(&self, cx: &mut PaintCx) {
        if self.rect.is_empty() {
            return;
        }
        self.toggle.paint(cx);
        self.list.paint(cx);
        let sep = cx.px(1).max(1);
        let ink = cx.tokens().color.separator;
        cx.fill(RectP { l: self.rect.r - sep, ..self.rect }, 0, ink);
    }

    pub fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Option<RailOut> {
        if let Some(ButtonOut::Clicked) = self.toggle.event(cx, ev) {
            return Some(RailOut::Toggle);
        }
        match self.list.event(cx, ev)? {
            SidebarOut::Activated(KEY_SETTINGS) => Some(RailOut::Settings),
            SidebarOut::Activated(key) => page_of(key).map(RailOut::Page),
            _ => None,
        }
    }
}

/// The slot of a page's node in the list: items are in registry order among the built ones, plus one.
fn key_slot(page: Page) -> u32 {
    let at = pages::built().iter().position(|p| *p == page).unwrap_or(0);
    at as u32 + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_window_collapses_the_bar_without_a_saved_choice() {
        let px = |v: i32| v;
        assert!(!collapsed(false, 760, px), "760 is wide enough");
        assert!(collapsed(false, 759, px), "under 760 it collapses");
        assert!(collapsed(true, 1600, px), "the saved choice collapses it at any width");
        assert_eq!(width(false, px), 184);
        assert_eq!(width(true, px), 48);
        assert!(!collapsed(false, 1140, |v| v * 3 / 2), "the width counts in logical px");
        assert!(collapsed(false, 1139, |v| v * 3 / 2));
    }

    #[test]
    fn keys_name_the_built_pages_only() {
        assert_eq!(page_of(key_of(Page::Processes)), Some(Page::Processes));
        assert_eq!(page_of(KEY_SETTINGS), None);
    }
}
