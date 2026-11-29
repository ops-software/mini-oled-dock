//! The pages of the window: one registry, one entry per page with the flag that says whether the page is built. The left
//! bar lists the built ones and the page chords reach them; a page that is not built is invisible and unreachable until its
//! owner flips the flag.

use oled_sys::i18n::S;
use oled_ui::{CommandId, Glyph};

use super::commands::{PAGE_DETAILS, PAGE_PERFORMANCE, PAGE_PROCESSES};
use crate::model::view::Page;
use crate::strings::k;

/// One page of the registry.
#[derive(Clone, Copy, Debug)]
pub struct PageEntry {
    pub page: Page,
    /// True once the page exists: a later lane flips it in its own commit.
    pub built: bool,
    pub glyph: Glyph,
    /// The page's name (a key of the app's strings).
    pub name: S,
    /// The command (and its Ctrl+n chord) that shows the page, for the pages that have one.
    pub command: Option<CommandId>,
}

/// Every page, in the order of the left bar.
pub const REGISTRY: [PageEntry; 5] = [
    PageEntry {
        page: Page::Processes,
        built: true,
        glyph: Glyph::PageProcesses,
        name: k::TASKS_TAB_PROCESSES,
        command: Some(PAGE_PROCESSES),
    },
    PageEntry {
        page: Page::Performance,
        built: true,
        glyph: Glyph::PagePerformance,
        name: k::TASKS_TAB_PERFORMANCE,
        command: Some(PAGE_PERFORMANCE),
    },
    PageEntry {
        page: Page::Details,
        built: true,
        glyph: Glyph::PageDetails,
        name: k::TASKS_TAB_DETAILS,
        command: Some(PAGE_DETAILS),
    },
    PageEntry {
        page: Page::Startup,
        built: false,
        glyph: Glyph::PageStartup,
        name: k::TASKS_TAB_STARTUP,
        command: None,
    },
    PageEntry {
        page: Page::Services,
        built: false,
        glyph: Glyph::PageServices,
        name: k::TASKS_TAB_SERVICES,
        command: None,
    },
];

/// The entry of a page.
pub fn entry(page: Page) -> &'static PageEntry {
    REGISTRY.iter().find(|e| e.page == page).unwrap_or(&REGISTRY[0])
}

/// The built pages, in the order of the bar.
pub fn built() -> Vec<Page> {
    REGISTRY.iter().filter(|e| e.built).map(|e| e.page).collect()
}

/// The page whose command is `id`, when it is built.
pub fn page_of_command(id: CommandId) -> Option<Page> {
    REGISTRY.iter().find(|e| e.built && e.command == Some(id)).map(|e| e.page)
}

/// The page after (or, with `back`, before) `current` in `pages`, wrapping round; `current` itself when it is the only
/// one or is not in the list (then the first).
pub fn cycle(pages: &[Page], current: Page, back: bool) -> Page {
    let Some(at) = pages.iter().position(|p| *p == current) else {
        return pages.first().copied().unwrap_or(current);
    };
    let n = pages.len();
    pages[if back { (at + n - 1) % n } else { (at + 1) % n }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_built_pages_are_listed() {
        let built = built();
        assert!(built.contains(&Page::Processes), "Processes is the page that exists");
        assert!(REGISTRY.iter().all(|e| built.contains(&e.page) == e.built));
        assert_eq!(page_of_command(PAGE_PROCESSES), Some(Page::Processes));
        assert_eq!(page_of_command(PAGE_PERFORMANCE).is_some(), entry(Page::Performance).built);
    }

    #[test]
    fn cycling_wraps_over_the_pages_it_is_given() {
        let three = [Page::Processes, Page::Performance, Page::Details];
        assert_eq!(cycle(&three, Page::Processes, false), Page::Performance);
        assert_eq!(cycle(&three, Page::Details, false), Page::Processes, "wraps forwards");
        assert_eq!(cycle(&three, Page::Processes, true), Page::Details, "wraps backwards");
        assert_eq!(cycle(&three, Page::Performance, true), Page::Processes);
        assert_eq!(cycle(&[Page::Processes], Page::Processes, false), Page::Processes, "one page stays");
        assert_eq!(cycle(&three, Page::Services, false), Page::Processes, "an unlisted page goes to the first");
    }
}
