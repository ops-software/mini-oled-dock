//! The key map (T5.4): every binding the kit does not own. The kit's table moves and selects; the command table binds the
//! chords of the window; this file takes the few keys that neither reaches: Ctrl+Tab over the pages, F6 over the regions,
//! the density chords the focused table would swallow, and Ctrl+wheel.

use oled_ui::model::TableOut;
use oled_ui::widgets::VirtualTable;
use oled_ui::{Chord, CommandId, Event, EventCx, Key, NodeId, RectP, WheelDelta};

use super::band::BAND;
use super::chrome::Chrome;
use super::commands::{DENSITY_COMPACT, DENSITY_STANDARD};
use super::head::{SEARCH, VIEW_MENU, VIEW_SEG};
use super::rail::{RAIL, RAIL_TOGGLE_BUTTON};
use super::rows::TasksTable;
use super::screen::TABLE;
use super::strip::Strip;
use crate::app::options::Density;

/// What the key map remembers: the density the table was last given.
#[derive(Default)]
pub struct KeyState {
    pub(crate) density: Option<Density>,
}

/// Ctrl+Tab (false) and Ctrl+Shift+Tab (true) on the way down: the next or previous page.
pub fn page_chord(ev: &Event) -> Option<bool> {
    match ev {
        Event::Key { key, down: true, mods, .. } if *key == Key::TAB && mods.ctrl() && !mods.alt() && !mods.win() => {
            Some(mods.shift())
        }
        _ => None,
    }
}

/// The regions F6 walks: the left bar, the page head, the resource strip (only while something in it takes the focus), the
/// command band (only while it has a button to give the focus to), the list.
const REGIONS: usize = 5;
const STRIP_REGION: usize = 2;
const BAND_REGION: usize = 3;

fn region_of(f: Option<NodeId>) -> usize {
    match f.map(|n| n.owner()) {
        Some(RAIL | RAIL_TOGGLE_BUTTON) => 0,
        Some(SEARCH | VIEW_SEG | VIEW_MENU) => 1,
        Some(BAND) => BAND_REGION,
        Some(o) if Strip::owns(o) => STRIP_REGION,
        _ => 4,
    }
}

/// The node that takes the focus when a region is entered: the current page's entry, the search field, the strip's link or
/// cell, the band's button, the table (which gives the focus to its current row). None for a strip or a band with nothing
/// that takes it.
fn region_node(chrome: &Chrome, strip: Option<NodeId>, band: Option<NodeId>, region: usize) -> Option<NodeId> {
    match region {
        0 => Some(chrome.rail_node()),
        1 => Some(chrome.head_node()),
        STRIP_REGION => strip,
        BAND_REGION => band,
        _ => Some(NodeId::new(TABLE, 0)),
    }
}

/// A key other than Esc; true when handled. T5.4: F6 and Shift+F6 (the toasts have taken theirs before this).
pub fn on_key(
    cx: &mut EventCx,
    st: &mut KeyState,
    ev: &Event,
    table: &mut VirtualTable<TasksTable>,
    chrome: &Chrome,
    strip: Option<NodeId>,
    band: Option<NodeId>,
) -> bool {
    let _ = (st, table);
    let Event::Key { key, down: true, mods, .. } = ev else { return false };
    if *key == Key::F6 && !mods.ctrl() && !mods.alt() && !mods.win() {
        let here = region_of(cx.focused());
        let mut to = here;
        for _ in 0..REGIONS {
            to = if mods.shift() { (to + REGIONS - 1) % REGIONS } else { (to + 1) % REGIONS };
            if let Some(node) = region_node(chrome, strip, band, to) {
                cx.set_focus(node);
                break;
            }
        }
        return true;
    }
    false
}

/// Plain Space while the table has the focus: what Enter does (the table keeps only Ctrl+Space).
pub fn space_out(cx: &EventCx, ev: &Event, table: &VirtualTable<TasksTable>) -> Option<TableOut> {
    let Event::Key { key, down: true, mods, .. } = ev else { return None };
    let plain = *key == Key::SPACE && !mods.ctrl() && !mods.shift() && !mods.alt() && !mods.win();
    let in_table = cx.focused().is_some_and(|f| f.owner() == TABLE);
    if plain && in_table {
        table.focused().map(TableOut::Activated)
    } else {
        None
    }
}

/// A command the app takes before the widgets see the event: Ctrl+= while the table has the focus (the table would
/// use it to fit the columns) and Ctrl+wheel over the list (up: Standard rows, down: Compact rows).
pub fn own_command(ev: &Event, table_focused: bool, list: RectP) -> Option<CommandId> {
    match ev {
        Event::Key { key, down: true, mods, .. } if table_focused => {
            let plus = *key == Key::OEM_PLUS && mods.ctrl() && !mods.alt() && !mods.win();
            plus.then_some(DENSITY_STANDARD)
        }
        Event::Wheel { pos, delta, horizontal: false, mods } if mods.ctrl() && list.contains(*pos) => {
            let (WheelDelta::Lines(n) | WheelDelta::Pixels(n)) = *delta;
            if n > 0.0 {
                Some(DENSITY_STANDARD)
            } else if n < 0.0 {
                Some(DENSITY_COMPACT)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// The chord of a text such as "Ctrl+1" as the sheet and the menus show it (the text itself when it is no chord).
pub fn chord_label(chord: &str, lang: oled_ui::UiLang) -> String {
    Chord::parse(chord).map_or_else(|| chord.to_string(), |c| c.label(lang))
}
