//! The gallery's goldens (K1a.6): every page x the golden matrix against apps/gallery/tests/golden/base (the set the CI
//! runner makes), or against the set GOLDEN_SET names (the untracked local one, for looking). Plus the a11y snapshot of
//! each page, compared as text.

use std::path::Path;

use gallery::{pages, preview};
use oled_ui::harness::golden;

#[test]
fn every_page_matches_its_goldens() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden");
    let diff = Path::new(env!("CARGO_TARGET_TMPDIR")).join("golden").join("gallery");
    for (name, _) in pages::REGISTRY {
        let cells = preview::cells_for(name);
        for cell in &cells {
            let Some(r) = preview::render(name, cell) else { break };
            golden::check(&root, &diff, &format!("{name}/{}", cell.name()), &r.image);
            if cell.name() == "en-96" {
                golden::check_text(&root, &diff, &format!("{name}/a11y.txt"), &r.dump);
            }
        }
    }
}

/// The click-states board is part of the matrix, and its one accent cell shows the accent: the pixels of the focus rings
/// and the selection bars are exactly #6CB6FF there, and nowhere on the default white board.
#[test]
fn the_click_states_board_has_its_accent_cell() {
    let cells = preview::cells_for("click_states");
    assert!(pages::REGISTRY.iter().any(|(n, _)| *n == "click_states"));
    let accent = cells.iter().find(|c| c.name() == "en-144-ghiaccio").expect("the accent cell");
    let plain = cells.iter().find(|c| c.name() == "en-144").expect("the default cell");
    let count = |cell: &preview::Cell| {
        let r = preview::render("click_states", cell).expect("the board renders");
        r.image.px.iter().filter(|p| **p == 0xFF6C_B6FF).count()
    };
    assert_eq!(count(plain), 0, "white by default: no accent pixel");
    assert!(count(accent) > 200, "the accent marks the focus rings and the selection bars");
}
