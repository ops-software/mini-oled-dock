//! The frame's scenes (the left bar, the page head, the status line, the Settings menu): their goldens (the CI runner's
//! base set, or the local one for looking) and the tests of how the frame behaves.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use oled_ui::geom::PointL;
use oled_ui::harness::{golden, Harness};
use oled_ui::theme::Tokens;
use oled_ui::MenuItem;
use tasks::app::args::PreviewLang;
use tasks::app::dock::RecordingDock;
use tasks::app::exec::RecordingExecutor;
use tasks::app::launch::RecordingLauncher;
use tasks::app::options::RailMode;
use tasks::model::view::Page;
use tasks::ui::chrome::SEARCH;
use tasks::ui::commands;
use tasks::ui::rail::{RAIL, RAIL_TOGGLE_BUTTON};
use tasks::ui::scene::{self, Scene};
use tasks::ui::screen::{InjectCommand, TasksScreen, TABLE};
use tasks::ui::strip::LINK;

const SCENES: [&str; 10] = [
    "frame_rail",
    "frame_rail_collapsed",
    "frame_rail_narrow",
    "frame_rail_hover",
    "frame_settings",
    "frame_settings_nodock",
    "frame_head_1280",
    "frame_head_800",
    "frame_paused",
    "frame_held",
];

fn load(name: &str) -> Scene {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes").join(format!("{name}.json"));
    Scene::load(&path).unwrap_or_else(|e| panic!("{e}"))
}

fn open(name: &str) -> Harness<TasksScreen> {
    let launcher = Arc::new(RecordingLauncher::default());
    let exec = Arc::new(RecordingExecutor::default());
    scene::open(&load(name), PreviewLang::En, 96, launcher, exec).unwrap_or_else(|e| panic!("{e}"))
}

fn owner(h: &Harness<TasksScreen>) -> Option<oled_ui::WidgetId> {
    h.focused().map(|n| n.owner())
}

fn centre(r: oled_ui::RectP) -> PointL {
    PointL { x: (r.l + r.r) / 2, y: (r.t + r.b) / 2 }
}

// ---- the goldens

/// OLED in English and Italian at four DPIs, and the pseudo-locale at 144.
fn matrix() -> Vec<(PreviewLang, u32)> {
    let mut v = Vec::new();
    for lang in [PreviewLang::En, PreviewLang::It] {
        for dpi in [96, 120, 144, 192] {
            v.push((lang, dpi));
        }
    }
    v.push((PreviewLang::Pseudo, 144));
    v
}

#[test]
fn golden_every_scene_matches() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden");
    let diff = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("golden").join("tasks");
    for name in SCENES {
        let scene = load(name);
        for (lang, dpi) in matrix() {
            let launcher = Arc::new(RecordingLauncher::default());
            let exec = Arc::new(RecordingExecutor::default());
            let mut h = scene::open_with(&scene, lang, dpi, Tokens::oled(), launcher, exec)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            h.assert_named();
            let cell = match lang {
                PreviewLang::En => "en",
                PreviewLang::It => "it",
                PreviewLang::Pseudo => "pseudo",
            };
            golden::check(&root, &diff, &format!("{name}/{cell}-{dpi}"), &h.render());
            if lang == PreviewLang::En && dpi == 96 {
                golden::check_text(&root, &diff, &format!("{name}/a11y.txt"), &h.a11y_dump());
            }
            if !h.menus().is_empty() {
                if let Some(img) = h.menu_image(0) {
                    golden::check(&root, &diff, &format!("{name}/{cell}-{dpi}-menu"), &img);
                }
            }
        }
    }
}

// ---- the left bar

#[test]
fn the_bar_lists_the_built_pages_and_settings() {
    let h = open("frame_rail");
    let dump = h.a11y_dump();
    assert!(dump.contains("Processes") && dump.contains("Performance"), "the built pages:\n{dump}");
    assert!(dump.contains("Settings"), "the foot entry:\n{dump}");
    assert!(!dump.contains("Startup apps"), "a page that is not built is not listed:\n{dump}");
    assert!(!h.screen().chrome().rail_collapsed());
    assert_eq!(h.screen().chrome().page(), Page::Processes);
}

#[test]
fn ctrl_b_collapses_the_bar_and_saves_the_choice() {
    let mut h = open("frame_rail");
    assert_eq!(h.screen().deps().options.get().rail, RailMode::Names);
    h.key("Ctrl+B");
    assert!(h.screen().chrome().rail_collapsed());
    assert_eq!(h.screen().deps().options.get().rail, RailMode::Icons, "the option the file would keep");
    h.key("Ctrl+B");
    assert!(!h.screen().chrome().rail_collapsed());
    assert_eq!(h.screen().deps().options.get().rail, RailMode::Names);
    h.assert_named();
}

#[test]
fn the_collapse_button_does_what_ctrl_b_does() {
    let mut h = open("frame_rail");
    // The button is the first thing in the bar: 8 px from the left and 6 from the top, 32 square.
    h.click(PointL { x: 8 + 16, y: 6 + 16 });
    assert!(h.screen().chrome().rail_collapsed());
    assert_eq!(h.screen().deps().options.get().rail, RailMode::Icons);
}

#[test]
fn a_narrow_window_collapses_the_bar_without_changing_the_choice() {
    let h = open("frame_rail_narrow");
    assert!(h.screen().chrome().rail_collapsed(), "700 px is under 760");
    assert_eq!(h.screen().deps().options.get().rail, RailMode::Names, "the saved choice stands");
    let h = open("frame_rail");
    assert!(!h.screen().chrome().rail_collapsed());
}

#[test]
fn ctrl_tab_visits_the_built_pages() {
    let mut h = open("frame_rail");
    h.key("Ctrl+Tab");
    assert_eq!(h.screen().chrome().page(), Page::Performance);
    h.key("Ctrl+Tab");
    assert_eq!(h.screen().chrome().page(), Page::Details);
    h.key("Ctrl+Tab");
    assert_eq!(h.screen().chrome().page(), Page::Processes, "wraps round");
    h.key("Ctrl+Shift+Tab");
    assert_eq!(h.screen().chrome().page(), Page::Details);
    // Each page has its own chord.
    h.key("Ctrl+2");
    assert_eq!(h.screen().chrome().page(), Page::Performance);
    h.key("Ctrl+1");
    assert_eq!(h.screen().chrome().page(), Page::Processes);
    h.key("Ctrl+3");
    assert_eq!(h.screen().chrome().page(), Page::Details);
    h.assert_named();
}

#[test]
fn f6_walks_the_bar_the_head_the_strip_the_band_and_the_list() {
    let mut h = open("frame_rail");
    let r = h.screen().table().row_rect(1).expect("a row on screen");
    h.click(centre(r));
    assert_eq!(owner(&h), Some(TABLE));
    let mut seen = Vec::new();
    for _ in 0..5 {
        h.key("F6");
        seen.push(owner(&h));
    }
    let band = Some(tasks::ui::band::BAND);
    assert_eq!(seen, [Some(RAIL), Some(SEARCH), Some(LINK), band, Some(TABLE)], "forwards");
    let mut back = Vec::new();
    for _ in 0..4 {
        h.key("Shift+F6");
        back.push(owner(&h));
    }
    assert_eq!(back, [band, Some(LINK), Some(SEARCH), Some(RAIL)], "backwards");
    h.assert_named();
}

#[test]
fn the_bar_toggle_is_a_stop_before_the_entries() {
    let mut h = open("frame_rail");
    h.key("Tab");
    assert_eq!(owner(&h), Some(RAIL_TOGGLE_BUTTON));
    h.key("Tab");
    assert_eq!(owner(&h), Some(RAIL));
}

// ---- the page head

#[test]
fn the_second_esc_in_the_search_returns_to_the_list() {
    let mut h = open("frame_rail");
    h.key("Ctrl+F").type_text("orb");
    assert_eq!(h.screen().chrome().query(), "orb");
    h.key("Esc");
    assert_eq!(h.screen().chrome().query(), "", "the first Esc clears it");
    assert_eq!(owner(&h), Some(SEARCH));
    h.key("Esc");
    assert_eq!(owner(&h), Some(TABLE), "the second returns to the list");
    h.assert_named();
}

#[test]
fn the_head_counts_while_a_query_stands() {
    let mut h = open("frame_head_1280");
    assert_eq!(h.screen().chrome().counted(), Some((5, 23)));
    let dump = h.a11y_dump();
    assert!(dump.contains("Processes"), "the title:\n{dump}");
    h.key("Esc");
    assert_eq!(h.screen().chrome().counted(), None);
}

#[test]
fn a_narrow_head_chooses_the_view_from_a_menu() {
    let wide = open("frame_head_1280").a11y_dump();
    assert!(wide.contains("RadioGroup"), "the segmented control names every view:\n{wide}");
    let narrow = open("frame_head_800").a11y_dump();
    assert!(narrow.contains("View: Grouped"), "under 820 px one menu button names the view:\n{narrow}");
    assert!(!narrow.contains("RadioGroup"), "and the views are in its menu:\n{narrow}");
}

#[test]
fn the_view_chords_still_work_and_the_control_follows() {
    let mut h = open("frame_head_800");
    h.key("Ctrl+T");
    assert!(h.a11y_dump().contains("View: Tree"));
}

// ---- the status line

#[test]
fn the_status_line_counts_processes_and_threads() {
    let h = open("frame_rail");
    let dump = h.a11y_dump();
    let totals = h.screen().chrome().totals();
    assert_eq!(totals.procs, 22, "the scene's processes without the idle one");
    assert!(dump.contains("22 processes"), "the status line:\n{dump}");
    assert!(dump.contains("threads"), "{dump}");
}

#[test]
fn paused_says_so_and_offers_to_resume() {
    let mut h = open("frame_paused");
    let dump = h.a11y_dump();
    assert!(dump.contains("Resume"), "the pause button reads Resume:\n{dump}");
    assert!(dump.contains("Paused"), "{dump}");
    h.key("Ctrl+P");
    assert!(h.a11y_dump().contains("Pause"), "and Pause again after it");
}

// ---- the Settings menu

fn label(i: &MenuItem) -> String {
    match i {
        MenuItem::Submenu { label, .. } | MenuItem::Custom { label, .. } => label.to_string(),
        MenuItem::Separator => "-".to_string(),
        MenuItem::Command(id) => format!("#{}", id.0),
        other => format!("{other:?}"),
    }
}

#[test]
fn the_settings_menu_has_the_items_of_the_spec_in_order() {
    let h = open("frame_settings");
    assert_eq!(h.menus().len(), 1, "F10 opens the menu");
    let labels: Vec<String> = h.menus()[0].items.iter().map(label).collect();
    let k = |id: oled_ui::CommandId| format!("#{}", id.0);
    assert_eq!(
        labels[..5],
        ["Refresh speed", "Density", "Resource strip", "Always on top", "Open sorted by"],
        "{labels:?}"
    );
    assert_eq!(labels[5], "-");
    assert_eq!(labels[6], "Accent colour...");
    assert_eq!(labels[7], "-");
    assert_eq!(labels[8], k(commands::KEYS));
    assert_eq!(labels[9], k(commands::ABOUT));
    assert_eq!(labels[10], "Open Windows Task Manager");
    assert!(matches!(h.menus()[0].at, oled_ui::Anchor::Above(_)), "it opens upward from the foot entry");
    // The resource strip's three modes.
    let strip = h.menus()[0].items.iter().find_map(|i| match i {
        MenuItem::Submenu { label, items, .. } if label.as_ref() == "Resource strip" => Some(items.len()),
        _ => None,
    });
    assert_eq!(strip, Some(3));
}

#[test]
fn alt_m_opens_the_same_menu() {
    let mut h = open("frame_rail");
    h.key("Alt+M");
    assert_eq!(h.menus().len(), 1);
}

#[test]
fn the_accent_item_opens_the_docks_appearance_page() {
    let mut h = open("frame_settings");
    let dock = Arc::new(RecordingDock::default());
    h.screen_mut().set_dock(dock.clone());
    let accent = h.menus()[0].items.iter().find_map(|i| match i {
        MenuItem::Custom { id, enabled, note, .. } if *id == commands::ACCENT_COLOUR => Some((*enabled, note.clone())),
        _ => None,
    });
    assert_eq!(accent, Some((true, None)), "enabled while the dock runs");
    h.send(Box::new(InjectCommand(commands::ACCENT_COLOUR)));
    assert_eq!(dock.asked(), [oled_sys::docklink::SettingsPage::Appearance]);
}

#[test]
fn without_a_dock_the_accent_item_is_off_and_says_why() {
    let h = open("frame_settings_nodock");
    let accent = h.menus()[0].items.iter().find_map(|i| match i {
        MenuItem::Custom { id, enabled, note, .. } if *id == commands::ACCENT_COLOUR => {
            Some((*enabled, note.as_ref().map(|n| n.to_string())))
        }
        _ => None,
    });
    assert_eq!(accent, Some((false, Some("The dock is not running".to_string()))));
}

#[test]
fn the_strip_choice_is_saved() {
    let mut h = open("frame_rail");
    assert_eq!(h.screen().deps().options.get().resource_strip, tasks::app::options::StripMode::Auto);
    h.send(Box::new(InjectCommand(commands::STRIP_LINE)));
    assert_eq!(h.screen().deps().options.get().resource_strip, tasks::app::options::StripMode::Line);
    h.send(Box::new(InjectCommand(commands::STRIP_OFF)));
    assert_eq!(h.screen().deps().options.get().resource_strip, tasks::app::options::StripMode::Off);
}
