//! The colour art page: every art at 16, 32 and 64 logical px, and a row at opacity 128 (hidden and cut items).

use std::cell::RefCell;

use super::Page;
use oled_ui::art::{Art, ArtCache};
use oled_ui::command::CommandTable;
use oled_ui::cx::{EventCx, LayoutCx, PaintCx};
use oled_ui::event::{Event, Reply};
use oled_ui::geom::{PointP, SizeL, SizeP};
use oled_ui::screen::Screen;
use oled_ui::strings::UiLang;
use oled_ui::theme::HcColors;

/// (logical size, image opacity) of each block.
const BLOCKS: [(i32, u32); 4] = [(16, 255), (32, 255), (64, 255), (16, 128)];
const COLUMNS: usize = 10;
const MARGIN: i32 = 12;
const COL_W: i32 = 72;
const BLOCK_GAP: i32 = 12;

fn pitch(size: i32) -> i32 {
    size + 12
}

fn rows() -> i32 {
    Art::all().len().div_ceil(COLUMNS) as i32
}

fn page_size() -> SizeL {
    let h: i32 = BLOCKS.iter().map(|(s, _)| rows() * pitch(*s)).sum::<i32>()
        + BLOCK_GAP * (BLOCKS.len() as i32 - 1)
        + MARGIN * 2;
    SizeL { w: MARGIN * 2 + COLUMNS as i32 * COL_W, h }
}

struct ArtPage {
    commands: CommandTable,
    cache: RefCell<ArtCache>,
}

impl Screen for ArtPage {
    fn layout(&mut self, _cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        let t = cx.tokens();
        let hc = t.high_contrast.then_some(HcColors {
            window: t.color.bg.rgb,
            window_text: t.color.fg_primary.rgb,
            highlight: t.color.fill_selected.rgb,
            highlight_text: t.color.fg_hot.rgb,
            gray_text: t.color.fg_disabled.rgb,
        });
        let all = Art::all();
        let mut cache = self.cache.borrow_mut();
        let mut y = MARGIN;
        for (size, opacity) in BLOCKS {
            let dev = cx.px(size);
            for (i, art) in all.iter().enumerate() {
                let (col, row) = ((i % COLUMNS) as i32, (i / COLUMNS) as i32);
                let x = MARGIN + col * COL_W + (COL_W - size) / 2;
                let top = y + row * pitch(size) + (pitch(size) - size) / 2;
                let img = cache.get(*art, dev as u32, hc.as_ref());
                cx.image(img, PointP { x: cx.px(x), y: cx.px(top) }, dev, opacity);
            }
            y += rows() * pitch(size) + BLOCK_GAP;
        }
    }

    fn event(&mut self, _cx: &mut EventCx, _ev: &Event) -> Reply {
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.commands
    }
}

/// Every art at three sizes and at half opacity; the art carries no text, so the page is the same in every language.
pub fn page(lang: UiLang) -> Option<Page> {
    let _ = lang;
    Some(Page {
        name: "art",
        size: page_size(),
        states: 1,
        screen: Box::new(ArtPage { commands: CommandTable::default(), cache: RefCell::new(ArtCache::new()) }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use oled_ui::geom::RectP;
    use oled_ui::harness::Harness;
    use oled_ui::theme::Tokens;

    #[test]
    fn every_art_leaves_ink_in_its_cell() {
        for dpi in [96u32, 144] {
            let p = page(UiLang::EN).unwrap();
            let img = Harness::new(p.screen, p.size, dpi, Tokens::oled()).render();
            let s = oled_ui::geom::Scale { dpi };
            let mut y = MARGIN;
            for (size, _) in BLOCKS {
                for i in 0..Art::all().len() {
                    let (col, row) = ((i % COLUMNS) as i32, (i / COLUMNS) as i32);
                    let x = MARGIN + col * COL_W + (COL_W - size) / 2;
                    let top = y + row * pitch(size) + (pitch(size) - size) / 2;
                    let cell = RectP::wh(s.px(x), s.px(top), s.px(size), s.px(size));
                    let c = img.crop(cell);
                    assert!(c.px.iter().any(|p| *p & 0x00FF_FFFF != 0), "art {i} at {size} px, {dpi} dpi is empty");
                }
                y += rows() * pitch(size) + BLOCK_GAP;
            }
        }
    }
}
