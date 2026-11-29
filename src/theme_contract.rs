//! Contract test: the dock's theme as the apps resolve it (filled by DS-THEME)

use oled_config::theme::{parse, to_json, Lang};
use oled_ui::theme::{theme_lang, SysOverlay, ThemeSpec, Tokens};

use crate::config::{Accent, Background, Config, Language, BACKGROUND_PRESETS};
use crate::theme_sync::project;
use oled_ui::theme::{Ink, ACCENT_PRESETS};

/// The text tokens that are white at some alpha: the dock has no white-level control yet, so they never move.
fn text_tokens(t: &Tokens) -> Vec<(&'static str, oled_ui::theme::Ink)> {
    let c = &t.color;
    vec![
        ("fg_primary", c.fg_primary),
        ("fg_hot", c.fg_hot),
        ("fg_secondary", c.fg_secondary),
        ("fg_secondary_hot", c.fg_secondary_hot),
        ("fg_tertiary", c.fg_tertiary),
        ("fg_disabled", c.fg_disabled),
    ]
}

#[test]
fn projection_resolves_to_the_dock_colours_in_the_apps() {
    let mut backgrounds: Vec<Background> = BACKGROUND_PRESETS.iter().map(|(_, b)| *b).collect();
    backgrounds.push(Background(0x1C1C1E));
    let oled = Tokens::oled();
    for bg in backgrounds {
        for (language, want) in [(Language::Auto, Lang::Auto), (Language::En, Lang::En), (Language::It, Lang::It)] {
            for bar_opacity in [40u8, 80, 95] {
                let cfg = Config { background: bg, language, bar_opacity, ..Config::default() };
                let tf = project(&cfg, 1);
                let spec = ThemeSpec::from(&tf);
                let tokens = Tokens::resolve(&spec, &SysOverlay::none());
                let (r, g, b) = cfg.background.rgb();
                assert_eq!(tokens.color.bg.rgb, (r, g, b), "background {:?}", bg);
                for ((name, got), (_, base)) in text_tokens(&tokens).into_iter().zip(text_tokens(&oled)) {
                    assert_eq!(got, base, "{name} for background {bg:?}, opacity {bar_opacity}");
                }
                let i18n = match language {
                    Language::Auto => oled_sys::i18n::Lang::Auto,
                    Language::En => oled_sys::i18n::Lang::En,
                    Language::It => oled_sys::i18n::Lang::It,
                };
                assert_eq!(theme_lang(tf.language), i18n);
                assert_eq!(tf.language, want);
                let bytes = to_json(&tf);
                assert_eq!(parse(bytes.as_bytes()), Ok((tf.clone(), vec![])), "round trip for {bg:?}");
            }
        }
    }
}

#[test]
fn every_accent_preset_round_trips_into_the_apps() {
    let mut backgrounds: Vec<Background> = BACKGROUND_PRESETS.iter().map(|(_, b)| *b).collect();
    backgrounds.push(Background(0x1C1C1E));
    let oled = Tokens::oled();
    for (name, rgb) in ACCENT_PRESETS {
        for bg in &backgrounds {
            let cfg = Config { background: *bg, accent: Accent::from_theme(rgb), ..Config::default() };
            let tf = project(&cfg, 1);
            let bytes = to_json(&tf);
            let (back, problems) = parse(bytes.as_bytes()).expect("the file parses");
            assert!(problems.is_empty(), "{name}: {problems:?}");
            assert_eq!(back, tf, "{name} on {bg:?}");
            let want = if rgb == oled_ui::theme::Rgb(255, 255, 255) { None } else { Some(rgb) };
            assert_eq!(back.look.seed.accent, want, "{name} on {bg:?}");
            let tokens = Tokens::resolve(&ThemeSpec::from(&back), &SysOverlay::none());
            let (r, g, b) = (u32::from(rgb.0), u32::from(rgb.1), u32::from(rgb.2));
            assert_eq!(tokens.color.accent_ui, Ink::solid(r, g, b), "{name} on {bg:?}");
            // The accent never moves a text token or the data colours.
            for ((token, got), (_, base)) in text_tokens(&tokens).into_iter().zip(text_tokens(&oled)) {
                assert_eq!(got, base, "{token} with {name} on {bg:?}");
            }
        }
    }
}

#[test]
fn the_default_accent_projects_to_null_and_the_file_keeps_its_bytes() {
    let tf = project(&Config::default(), 0);
    assert_eq!(tf.look.seed.accent, None);
    let json = to_json(&tf);
    assert!(json.contains("\"accent\": null,"), "{json}");
    // The file of a default config is the default file with the dock's name and generation: nothing else moved.
    let want = oled_config::theme::ThemeFile { writer: tf.writer.clone(), ..Default::default() };
    assert_eq!(json, to_json(&want));
    // White, written out by hand, is the same file as no accent.
    let white = Config { accent: Accent::WHITE, ..Config::default() };
    assert_eq!(to_json(&project(&white, 0)), json);
    // Any other value is written as #RRGGBB.
    let ice = Config { accent: Accent(0x6CB6FF), ..Config::default() };
    assert!(to_json(&project(&ice, 0)).contains("\"accent\": \"#6CB6FF\","));
}

#[test]
fn the_dock_ignores_the_accent_for_its_own_colours() {
    let plain = project(&Config::default(), 0);
    let lime = project(&Config { accent: Accent(0xB5E35B), ..Config::default() }, 0);
    let mut moved = lime.clone();
    moved.look.seed.accent = None;
    assert_eq!(moved, plain, "only the accent seed differs");
}

#[test]
fn dock_default_is_the_apps_default() {
    let tf = project(&Config::default(), 0);
    let tokens = Tokens::resolve(&ThemeSpec::from(&tf), &SysOverlay::none());
    let mut want = Tokens::oled();
    want.generation = tokens.generation;
    assert_eq!(tokens, want);
}
