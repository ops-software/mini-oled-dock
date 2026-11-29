//! List mode: one row per process, flat. Filled by TA-T1a (T1.2); Tree and List together by TA-T3a (T3.2).

use std::cmp::Ordering;

use oled_sysmon::{ProcKey, ProcRow};

use super::rows::{sort_value as value, Decor, RowEntry, RowKind};
use super::view::{SortState, View};
use crate::app::resolver::NameBook;
use crate::model::view::ColumnId;
use crate::strings::{k, t};

/// The separator between the leading name of a row and the tertiary text after it.
pub const SEP: &str = " \u{b7} ";

/// A label of `head` and a tertiary `tail` after the separator.
pub fn tailed(head: &str, tail: &str) -> Decor {
    Decor { head: head.to_string(), tail: format!("{SEP}{tail}"), hung: false }
}

/// The image name without its extension: what a row shows of a program nobody has named yet.
pub fn stem(image: &str) -> &str {
    match image.len().checked_sub(4) {
        Some(at) if image.is_char_boundary(at) && image[at..].eq_ignore_ascii_case(".exe") => &image[..at],
        _ => image,
    }
}

/// The processes that own a window that does not respond.
pub fn hung_owners(v: &View) -> Vec<ProcKey> {
    v.frame().windows.iter().filter(|w| w.hung).map(|w| w.owner).collect()
}

/// The role of a service host: its first service by display name, "+n" for the others, two spaces before it.
pub fn service_role(v: &View, pid: u32) -> Option<String> {
    let list = v.frame().services.for_pid(pid);
    let first = list.iter().min_by_key(|e| e.display.to_lowercase())?;
    let more = if list.len() > 1 {
        format!(" {}", oled_sys::i18n::subst(&t(v.lang(), k::TASKS_ROW_MORE), &[("n", &(list.len() - 1).to_string())]))
    } else {
        String::new()
    };
    Some(format!("{ROLE_GAP}{}{more}", first.display))
}

/// Between a program's name and its role: about 8 px of the row's text.
pub const ROLE_GAP: &str = "  ";

/// The label of a process row of Tree or List: the name of its program (the image name without its extension until the
/// resolver gives one), and in tertiary after it the role of a service host. Never the exe name, never a window title.
pub fn named_decor(v: &View, names: &NameBook, index: usize, p: &ProcRow, hung: &[ProcKey]) -> Decor {
    let exe = v.info_rows().get(index).filter(|i| i.key == p.key).and_then(|i| i.exe);
    let known = exe.and_then(|e| names.name_of_exe(e));
    let mut image = String::new();
    v.proc_name(p.key, &mut image);
    let host = image.eq_ignore_ascii_case("svchost.exe");
    let head = match (known, host) {
        (Some(n), _) => n.to_string(),
        (None, true) => t(v.lang(), k::TASKS_ROW_SERVICE_HOST_NAME).into_owned(),
        (None, false) => stem(&image).to_string(),
    };
    let tail = if host { service_role(v, p.key.pid).unwrap_or_default() } else { String::new() };
    Decor { head, tail, hung: hung.contains(&p.key) }
}

/// The rows of List mode: every process of the newest frame, in the order of the sort (ties by process key).
pub fn build(v: &View, names: &NameBook, rows: &mut Vec<RowEntry>) {
    v.clear_decor();
    let start = rows.len();
    let hung = hung_owners(v);
    for (i, p) in v.procs().rows.iter().enumerate() {
        let e = v.proc_entry(p);
        v.set_decor(e.key, named_decor(v, names, i, p, &hung));
        rows.push(e);
    }
    sort_rows(v, rows.get_mut(start..).unwrap_or(&mut []));
}

/// The order of two rows under a sort; `name_a` and `name_b` are their lower-cased image names when the sort is by
/// name. A row without the value sorts last, whatever the direction.
pub fn cmp_by_sort(s: SortState, a: &RowEntry, b: &RowEntry, name_a: Option<&str>, name_b: Option<&str>) -> Ordering {
    if s.column == ColumnId::Name {
        let o = name_a.unwrap_or("").cmp(name_b.unwrap_or(""));
        return if s.descending { o.reverse() } else { o };
    }
    match (value(a, s.column), value(b, s.column)) {
        (Some(x), Some(y)) => {
            let o = x.partial_cmp(&y).unwrap_or(Ordering::Equal);
            if s.descending {
                o.reverse()
            } else {
                o
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// A stable sort by the view's column: the processes arrive in key order, so equal values stay in key order.
pub(super) fn sort_rows(v: &View, rows: &mut [RowEntry]) {
    let s = v.sort();
    if s.column == ColumnId::Name {
        let mut keyed: Vec<(String, usize)> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let name = if let RowKind::Proc(k) = r.kind { v.shown_name(r.key, k) } else { String::new() };
                (name.to_lowercase(), i)
            })
            .collect();
        keyed.sort_by(|a, b| if s.descending { b.0.cmp(&a.0) } else { a.0.cmp(&b.0) }.then(a.1.cmp(&b.1)));
        let order: Vec<usize> = keyed.into_iter().map(|(_, i)| i).collect();
        let mut taken: Vec<Option<RowEntry>> = rows.iter().cloned().map(Some).collect();
        for (slot, i) in rows.iter_mut().zip(order) {
            if let Some(r) = taken[i].take() {
                *slot = r;
            }
        }
        return;
    }
    rows.sort_by(|a, b| cmp_by_sort(s, a, b, None, None));
}
