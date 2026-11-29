//! The context menu of a row or a selection (T3.9): the verb with its description and chord, End now, End process
//! tree, Efficiency mode and Priority, the file's own acts (Open file location, Search online, Properties, Copy
//! path), Restart Windows Explorer on the shell, Expand and Collapse, Open Windows Task Manager; refused items stay in
//! the menu, disabled, with their reason. Nothing asks for a confirmation: the menu is the protection (SPEC-tasks
//! 5.4.5). The facts and the plan are the command band's (band.rs), so both offer the same things for the same reasons.

use oled_ui::model::RowKey;
use oled_ui::node::Text;
use oled_ui::verbs::Verb;
use oled_ui::{Anchor, CommandId, EventCx, Glyph, MenuItem, PointP, UiLang};

use super::actions::{self, RowVerb};
use super::band::{self, Avail, Plan, RowFacts};
use super::commands::{
    CLOSE_OR_END, COLLAPSE_ROW, COPY_PATH, END_NOW, END_ONLY, END_TREE, EXPAND_ROW, GO_DETAILS, OPEN_PATH,
    OPEN_WINDOWS_TM, PROPERTIES, RESTART_EXPLORER, SEARCH_ONLINE,
};
use super::list::SEP;
use super::order;
use super::pages;
use super::rows::RowKind;
use super::screen::TasksScreen;
use crate::model::view::Page;
use crate::strings::{k, t};

/// A process row's title: its image name and its PID.
fn proc_title(name: &str, pid: u32) -> String {
    let mut s = String::with_capacity(name.len() + 12);
    s.push_str(name);
    s.push_str(SEP);
    s.push_str(&pid.to_string());
    s
}

fn chord(v: Verb, lang: UiLang) -> Option<Text> {
    v.chord().map(|c| Text::from(c.label(lang)))
}

fn item(id: CommandId, label: Text, chord: Option<Text>, enabled: bool, note: Option<Text>) -> MenuItem {
    MenuItem::Custom { id, label, glyph: None, chord, enabled, checked: None, note, danger: false }
}

/// A row of the file's acts or of the plan: disabled with its reason.
fn plan_item(id: CommandId, key: oled_sys::i18n::S, glyph: Glyph, a: &Avail, lang: UiLang) -> MenuItem {
    MenuItem::Custom {
        id,
        label: t(lang, key),
        glyph: Some(glyph),
        chord: None,
        enabled: a.enabled,
        checked: None,
        note: if a.enabled { None } else { a.why.clone() },
        danger: false,
    }
}

/// The menu of `rows` (one row, or a multi-selection).
fn items(rows: &[RowFacts], lang: UiLang, page: Page) -> Vec<MenuItem> {
    let subst = |key, args: &[(&str, &str)]| Text::from(oled_sys::i18n::subst(&t(lang, key), args));
    let p: Plan = band::plan(rows, lang);
    let mut v = Vec::new();
    match rows {
        [] => return v,
        [r] => {
            let n = r.members.len().to_string();
            // A process is named by its image in the verbs, an app by its name.
            let name = if r.image.is_empty() { &r.name } else { &r.image };
            let title = match (r.kind, r.pid) {
                (RowKind::Proc(_), Some(pid)) => Text::from(proc_title(&r.image, pid)),
                _ => subst(k::TASKS_MENU_TITLE_GROUP, &[("app", &r.name), ("n", &n)]),
            };
            v.push(MenuItem::Header(title));
            let enabled = r.end_refused.is_none();
            let reason = r.end_refused.clone().flatten();
            let (label, hint, desc) = match r.verb {
                RowVerb::Close => (
                    subst(k::TASKS_VERB_CLOSE_APP, &[("app", name)]),
                    chord(Verb::Close, lang),
                    Verb::Close.description(lang),
                ),
                RowVerb::End => (
                    subst(k::TASKS_VERB_END_APP, &[("app", name)]),
                    chord(Verb::End, lang),
                    Verb::End.description(lang),
                ),
                RowVerb::EndTask => (t(lang, k::TASKS_VERB_END_TASK), None, t(lang, k::TASKS_VERB_END_TASK_DESC)),
            };
            v.push(item(CLOSE_OR_END, label, hint, enabled, if enabled { Some(desc) } else { reason.clone() }));
            // An app that can be closed can also be ended outright, from the menu.
            if r.verb == RowVerb::Close {
                let label = subst(k::TASKS_VERB_END_APP, &[("app", name)]);
                v.push(item(END_ONLY, label, None, enabled, reason.clone()));
            }
            // Part of Windows: End task is the one way, and the keys do not reach it.
            if r.verb != RowVerb::EndTask {
                v.push(item(END_NOW, Verb::EndNow.label(lang), chord(Verb::EndNow, lang), enabled, reason.clone()));
            }
            if matches!(r.kind, RowKind::Proc(_)) {
                v.push(item(END_TREE, t(lang, k::TASKS_VERB_END_TREE), None, enabled, reason));
            }
        }
        many => {
            let n = many.len().to_string();
            let title = subst(k::TASKS_MENU_TITLE_MANY, &[("n", &n)]);
            v.push(MenuItem::Header(title));
            // Refused rows are skipped by the executor and named in their notes; all refused: disabled.
            let enabled = many.iter().any(|r| r.end_refused.is_none());
            let reason = if enabled { None } else { many.iter().find_map(|r| r.end_refused.clone().flatten()) };
            if many.iter().all(|r| r.verb == RowVerb::Close) {
                let label = subst(k::TASKS_VERB_CLOSE_MANY, &[("n", &n)]);
                v.push(item(CLOSE_OR_END, label, chord(Verb::Close, lang), enabled, reason.clone()));
            }
            let keys = !many.iter().any(|r| r.verb == RowVerb::EndTask);
            let hint = if keys { chord(Verb::EndNow, lang) } else { None };
            v.push(item(END_NOW, subst(k::TASKS_VERB_END_MANY_NOW, &[("n", &n)]), hint, enabled, reason));
        }
    }
    v.push(MenuItem::Separator);
    v.push(band::efficiency_item(&p, lang));
    v.push(band::priority_submenu(&p, lang));
    if rows.len() == 1 {
        v.push(MenuItem::Separator);
        v.push(plan_item(OPEN_PATH, k::TASKS_BAND_OPEN_PATH, Glyph::LineFolder, &p.open_path, lang));
        v.push(plan_item(SEARCH_ONLINE, k::TASKS_BAND_SEARCH_ONLINE, Glyph::LineGlobe, &p.search, lang));
        v.push(plan_item(PROPERTIES, k::TASKS_BAND_PROPERTIES, Glyph::LineInfo, &p.properties, lang));
        v.push(plan_item(COPY_PATH, k::TASKS_BAND_COPY_PATH, Glyph::CmdCopy, &p.copy_path, lang));
        let mut more = Vec::new();
        if page == Page::Processes && pages::entry(Page::Details).built {
            more.push(plan_item(
                GO_DETAILS,
                k::TASKS_BAND_GO_DETAILS,
                Glyph::PageDetails,
                &Avail { enabled: true, why: None },
                lang,
            ));
        }
        if p.restart {
            more.push(plan_item(
                RESTART_EXPLORER,
                k::TASKS_BAND_RESTART_EXPLORER,
                Glyph::Restart,
                &Avail { enabled: true, why: None },
                lang,
            ));
        }
        if p.expand {
            more.push(plan_item(
                EXPAND_ROW,
                k::TASKS_BAND_EXPAND,
                Glyph::ChevronDown,
                &Avail { enabled: true, why: None },
                lang,
            ));
        }
        if p.collapse {
            more.push(plan_item(
                COLLAPSE_ROW,
                k::TASKS_BAND_COLLAPSE,
                Glyph::ChevronUp,
                &Avail { enabled: true, why: None },
                lang,
            ));
        }
        if !more.is_empty() {
            v.push(MenuItem::Separator);
            v.extend(more);
        }
    }
    v.push(MenuItem::Separator);
    let tm = t(lang, k::TASKS_MORE_WINDOWS_TM);
    v.push(item(OPEN_WINDOWS_TM, tm, None, true, Some(t(lang, k::TASKS_MORE_WINDOWS_TM_DESC))));
    v
}

/// TableOut::ContextMenu (right click, Shift+F10, the Menu key), taken at the end of the call with the whole screen
/// (actions::end_call). The kit has selected the row unless the selection held it: the menu acts on the selection
/// then, else on the row; a row with no verb (a section, the hardware row, a ghost) opens no menu. While it is open
/// the order holds, and a pick acts on the rows it showed.
pub fn open(cx: &mut EventCx, s: &mut TasksScreen, key: Option<RowKey>, at: PointP) {
    let Some(key) = key else { return };
    let lang = cx.lang();
    let mut keys = actions::selected_keys(&s.table);
    if !keys.contains(&key) {
        keys = vec![key];
    }
    let rows = band::gather(s, &keys, lang);
    if rows.is_empty() {
        return;
    }
    cx.open_menu(items(&rows, lang, s.chrome.page()), Anchor::Point(at));
    order::note_menu_open(&mut s.p.order);
    s.p.actions.set_menu(rows.iter().map(|r| r.key).collect());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::args::PreviewLang;
    use crate::app::exec::RecordingExecutor;
    use crate::app::launch::RecordingLauncher;
    use crate::ui::grouped::HostEnv;
    use crate::ui::scene::{self, Scene, SceneProc, SceneWindow};
    use oled_sysmon::ProcKey;
    use oled_ui::harness::Harness;
    use oled_ui::model::ListModel;
    use oled_ui::PointL;
    use std::sync::Arc;

    fn proc(pid: u32, image: &str, path: &str) -> SceneProc {
        SceneProc {
            pid,
            created: 133_500_000_000_000_000 + u64::from(pid) * 1000,
            parent: 1000,
            session: 1,
            image: image.to_string(),
            path: Some(path.to_string()),
            cpu: vec![0.2],
            ws_private: 20 << 20,
            io: vec![0.0],
            threads: 4,
            handles: 100,
            base_prio: 8,
        }
    }

    /// The T3c scene with the dock beside tasks.exe and Tasks itself, each with a window; Tasks is pid 6500, Quill
    /// can only be ended by an administrator.
    fn rig() -> Harness<TasksScreen> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes").join("t3c_actions.json");
        let mut s = Scene::load(&path).unwrap_or_else(|e| panic!("{e}"));
        s.size = [760, 760];
        s.procs.push(proc(6000, "dock.exe", "C:\\Apps\\Suite\\dock.exe"));
        s.procs.push(proc(6500, "tasks.exe", "C:\\Apps\\Suite\\tasks.exe"));
        s.windows.push(SceneWindow { pid: 6000, identity: "dock-id".into(), hung: false });
        s.windows.push(SceneWindow { pid: 6500, identity: "tasks-id".into(), hung: false });
        let exec = Arc::new(RecordingExecutor::default());
        let mut h = scene::open(&s, PreviewLang::En, 96, Arc::new(RecordingLauncher::default()), exec)
            .unwrap_or_else(|e| panic!("{e}"));
        let quill = ProcKey { pid: 5000, created: 133_500_000_005_000_000 };
        let sc = h.screen_mut();
        sc.p.actions.set_env(HostEnv { shell_pid: Some(1000), own_pid: 6500, session: 1 });
        sc.p.actions.set_fixture_limited(vec![quill]);
        sc.deps.install_dir = Some(std::path::PathBuf::from("C:\\Apps\\Suite"));
        h
    }

    /// Right-clicks the row of `pid` (a process row, or the group whose oldest member it is) and returns the menu.
    fn menu_of(h: &mut Harness<TasksScreen>, pid: u32) -> Vec<MenuItem> {
        let row = {
            let g = h.screen().parts().grouped.grouping();
            let grp = g.groups.iter().find(|x| x.members.first().is_some_and(|m| m.pid == pid)).expect("a group");
            let key = match grp.key {
                crate::model::group::AppKey::Single(p) => crate::ui::rows::proc_key(p),
                other => crate::ui::rows::group_key(other),
            };
            h.screen().table().model().row_of(key).expect("a row")
        };
        let r = h.screen().table().row_rect(row).expect("on screen");
        h.right_click(PointL { x: (r.l + r.r) / 2, y: (r.t + r.b) / 2 });
        h.menus().last().expect("a menu").items.clone()
    }

    /// The verb item: (enabled, note).
    fn verb_item(items: &[MenuItem]) -> (bool, Option<String>) {
        items
            .iter()
            .find_map(|i| match i {
                MenuItem::Custom { id, enabled, note, .. } if *id == CLOSE_OR_END => {
                    Some((*enabled, note.as_ref().map(|n| n.to_string())))
                }
                _ => None,
            })
            .expect("the verb item")
    }

    #[test]
    fn menu_disabled_reasons() {
        let mut h = rig();
        let cases = [
            (600, "Windows stops if this ends"),
            (800, "Windows services stop from Services"),
            (6000, "Use Exit dock"),
            (6500, "Use Close (Ctrl+W)"),
            (1000, "The taskbar and desktop would close"),
            (5000, "Needs administrator rights. Use Windows Task Manager for this one."),
        ];
        for (pid, why) in cases {
            let items = menu_of(&mut h, pid);
            assert_eq!(verb_item(&items), (false, Some(why.to_string())), "pid {pid}");
            // Every act that ends the row is disabled with the reason; Open Windows Task Manager stays.
            for i in &items {
                if let MenuItem::Custom { id, enabled, .. } = i {
                    if [CLOSE_OR_END, END_NOW, END_TREE, END_ONLY].contains(id) {
                        assert!(!*enabled, "pid {pid}: {id:?}");
                    }
                    if *id == OPEN_WINDOWS_TM {
                        assert!(*enabled, "pid {pid}");
                    }
                }
            }
            h.key("Esc");
        }
        // An ordinary app: enabled, with the verb's description.
        let items = menu_of(&mut h, 2000);
        assert_eq!(verb_item(&items), (true, Some("Asks it to close. It may ask to save.".to_string())));
    }
}
