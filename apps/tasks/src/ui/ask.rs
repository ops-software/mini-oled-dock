//! What the rows on screen ask the resolver for: the identity of their windows, the name and the icon of their program,
//! visible rows first and each key once per session; and the answers the rows show (the placeholder tile until the
//! icon arrives).

use std::ops::Range;

use oled_shellmodel::identity::key_from_exe_path;
use oled_sysmon::ProcKey;
use oled_ui::art::Art;
use oled_ui::model::ListModel;

use super::grouped::is_service_host;
use super::rows::{RowIcon, RowKind, TasksTable};
use super::view::View;
use crate::app::resolver::{Ask, NameBook, Request, Resolver};
use crate::model::classify::ImagePath;
use crate::model::group::{AppKey, ExeId, Group, Grouping, IdentityId};
use crate::model::view::Section;

/// The program a row stands for: the process whose exe tells its name and icon, the identity its icon is filed under
/// and the processes whose windows give it an identity.
struct Subject<'a> {
    pk: ProcKey,
    identity: Option<IdentityId>,
    group: Option<&'a Group>,
}

fn subject_of_group<'a>(g: &'a Group) -> Option<Subject<'a>> {
    let pk = g.members.first().copied()?;
    let identity = match g.key {
        AppKey::App(id) => Some(id),
        _ => None,
    };
    Some(Subject { pk, identity, group: Some(g) })
}

/// Asks for the visible rows `window` of `model` and tells the model what the book knows. true when a row's icon
/// changed (the caller repaints). `resolver` None (scenes, before the thread started): nothing is asked, nothing is
/// marked as asked.
pub fn visible(
    v: &View,
    grouping: &Grouping,
    names: &mut NameBook,
    model: &mut TasksTable,
    window: Range<usize>,
    resolver: Option<&Resolver>,
    px: u16,
) -> bool {
    let frame = v.frame();
    let mut changed = false;
    let end = window.end.min(model.rows.len());
    for i in window.start.min(end)..end {
        let (key, kind, parent, section) = {
            let e = &model.rows[i];
            (e.key, e.kind, e.parent, e.section)
        };
        let group_of = |ak: AppKey| grouping.groups.iter().find(|g| g.key == ak);
        let subject = match kind {
            RowKind::Section(_) | RowKind::Hardware => continue,
            RowKind::Group(ak) => group_of(ak).and_then(subject_of_group),
            RowKind::Proc(pk) | RowKind::Ghost(pk) => {
                // A member of a group is that group's program.
                let parent_group = parent.and_then(|p| model.row_of(p)).and_then(|r| match model.rows[r].kind {
                    RowKind::Group(ak) => group_of(ak),
                    _ => None,
                });
                match parent_group {
                    Some(g) => subject_of_group(g),
                    None => Some(Subject { pk, identity: None, group: None }),
                }
            }
        };
        let Some(sub) = subject else { continue };
        let path = match frame.paths.get(sub.pk) {
            Some(ImagePath::Path(p)) => Some(p.to_string()),
            _ => None,
        };
        let path_pending = frame.paths.get(sub.pk).is_none();
        let exe_id: Option<ExeId> = v
            .procs()
            .index_of(sub.pk)
            .and_then(|ix| v.info_rows().get(ix))
            .filter(|i| i.key == sub.pk)
            .and_then(|i| i.exe);
        let identity = sub.identity.or_else(|| path.as_deref().map(|p| IdentityId(v.intern(&key_from_exe_path(p)))));
        let art = if is_service_host(v, sub.pk) {
            Art::ProcService
        } else if section == Some(Section::Windows) {
            Art::ProcWindows
        } else {
            Art::Program
        };
        changed |= model.set_row_icon(key, RowIcon { identity, art, pending: path_pending && identity.is_none() });
        if let Some(id) = identity {
            changed |= model.note_icon(id, names.icon_state(id), names.icon_of(id));
        }
        let (Some(resolver), Some(path)) = (resolver, path) else { continue };
        let windows: Vec<_> = frame
            .windows
            .iter()
            .filter(|w| match sub.group {
                Some(g) => g.members.contains(&w.owner),
                None => w.owner == sub.pk,
            })
            .collect();
        // The identity of each window of the program.
        for w in &windows {
            let make = || {
                let exe = match frame.paths.get(w.owner) {
                    Some(ImagePath::Path(p)) => p.to_string(),
                    _ => String::new(),
                };
                Request::Identity { hwnd: w.hwnd, pid: w.owner.pid, exe }
            };
            names.ask(resolver, Ask::Identity(w.hwnd, w.owner.pid), make, true);
        }
        let aumid = windows.iter().find_map(|w| names.identity(w.hwnd, w.owner.pid)).and_then(|i| i.aumid.clone());
        // The program's name, by its identity and by its exe.
        if let (Some(id), Some(_)) = (sub.identity, sub.group) {
            let make = || Request::Name {
                identity: Some(id),
                exe_id,
                key: v.interned(id.0),
                exe: path.clone(),
                aumid: aumid.clone(),
            };
            names.ask(resolver, Ask::Name(id), make, true);
        }
        if let Some(e) = exe_id {
            let make = || Request::Name {
                identity: None,
                exe_id: Some(e),
                key: key_from_exe_path(&path),
                exe: path.clone(),
                aumid: None,
            };
            names.ask(resolver, Ask::ExeName(e), make, true);
        }
        if let Some(id) = identity {
            let make = || Request::Icon { identity: id, exe: path, aumid, px };
            names.ask(resolver, Ask::Icon(id), make, true);
        }
    }
    changed
}
