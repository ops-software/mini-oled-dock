//! The window's language follows the suite's: the same setting gives the same language as the task manager, and
//! every text has its Italian.

use oled_sys::i18n::Lang;
use oled_ui::UiLang;

/// What the task manager does at start-up for a setting: apply it to the process, then ask the kit.
fn tasks_choice(setting: Lang) -> UiLang {
    oled_sys::i18n::apply(setting);
    UiLang::from_lang(setting)
}

#[test]
fn the_window_picks_the_language_the_way_the_task_manager_does() {
    for first in [Lang::It, Lang::En] {
        for setting in [Lang::Auto, Lang::En, Lang::It] {
            // The process may carry a language set earlier (a changed config); the choice must not depend on it.
            oled_sys::i18n::apply(first);
            let own = files_engine::langfile::resolve_lang(setting);
            let other = tasks_choice(setting);
            assert_eq!(own, other, "setting {setting:?} after {first:?}");
        }
    }
}

#[test]
fn auto_follows_the_windows_language() {
    // The reference the dock uses for "auto": the user's default UI language.
    let windows_italian = files_engine::strings::lang() == files_engine::strings::Lang::It;
    for first in [Lang::It, Lang::En] {
        oled_sys::i18n::apply(first);
        let l = files_engine::langfile::resolve_lang(Lang::Auto);
        assert_eq!(l.italian, windows_italian, "auto after {first:?}");
    }
}

fn keys(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(" = ")?;
            Some((k.trim().trim_matches('"').to_string(), v.trim().trim_matches('"').to_string()))
        })
        .collect()
}

/// Texts that read the same in both languages (a name, a unit, a symbol).
const SAME: &[&str] = &[
    "files.app.title_beta",
    "files.app.beta",
    "files.app.home",
    "files.type.file",
    "files.size.b",
    "files.size.kb",
    "files.size.mb",
    "files.size.gb",
    "files.size.tb",
    "files.ops.chip",
    "files.ops.eta_min",
    "files.ops.eta_s",
    "files.side.drive",
    "files.side.home",
    "files.side.known_desktop",
    "files.filter.audio",
    "files.filter.video",
    "files.ops.chip_paste",
];

#[test]
fn every_text_has_its_italian() {
    let en = keys(include_str!("../strings/en.toml"));
    let it = keys(include_str!("../strings/it.toml"));
    assert!(en.len() > 200);
    for (k, v) in &en {
        let Some((_, t)) = it.iter().find(|(ik, _)| ik == k) else { panic!("{k}: no Italian") };
        assert!(!t.is_empty(), "{k}: empty Italian");
        if t == v {
            assert!(SAME.contains(&k.as_str()), "{k}: the Italian is the English text");
        }
    }
    assert_eq!(en.len(), it.len(), "keys only in the Italian file");
}
