//! Three-way merge of diverged backups. With a common ancestor (`base`),
//! fields changed on one side win, tags set-merge, deletion beats an
//! unchanged note; without one, differing notes sharing an id conflict.
//! Folders match by name (ids are per-device) and are unioned.
use crate::{normalize_tags, Library as Lib, Note};
use std::collections::{BTreeMap, BTreeSet};
/// How genuine conflicts (both sides changed the same thing) resolve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Strategy {
    Ours,
    Theirs,
    /// Larger `updatedAt` wins (ties: ours); delete-vs-modify keeps the
    /// modified note, as a deletion has no timestamp.
    #[default]
    Newer,
    /// Ours stays; theirs is added as `"<title> (conflict copy)"`.
    KeepBoth,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictKind {
    BothModified,
    DeleteVsModify,
    BothAdded,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    pub note_id: i64,
    pub title: String,
    pub kind: ConflictKind,
    pub fields: Vec<&'static str>,
    pub resolution: String,
}
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MergeReport {
    pub added: usize,
    pub updated: usize,
    pub deleted: usize,
    pub unchanged: usize,
    pub conflicts: Vec<Conflict>,
}
fn folder(lib: &Lib, n: &Note) -> Option<String> {
    lib.folder_name(n.folder_id).map(|s| s.to_lowercase())
}
fn same(a: (&Lib, &Note), b: (&Lib, &Note)) -> bool {
    a.1.title == b.1.title
        && a.1.body == b.1.body
        && a.1.tags == b.1.tags
        && a.1.pinned == b.1.pinned
        && a.1.archived == b.1.archived
        && folder(a.0, a.1) == folder(b.0, b.1)
}
fn adopt(out: &mut Lib, src: &Lib, note: &Note) {
    let mut copy = note.clone();
    copy.folder_id = src
        .folder_name(note.folder_id)
        .map(|n| out.folder_id_or_create(n));
    out.notes.push(copy);
}
fn merge_tags(base: &[String], ours: &[String], theirs: &[String]) -> Vec<String> {
    let set = |v: &[String]| v.iter().cloned().collect::<BTreeSet<_>>();
    let (b, o, t) = (set(base), set(ours), set(theirs));
    normalize_tags(
        o.intersection(&t)
            .chain(o.difference(&b))
            .chain(t.difference(&b))
            .cloned()
            .collect(),
    )
}
/// `Some(true)` ours wins, `Some(false)` theirs, `None` keep both.
fn winner(s: Strategy, o: &Note, t: &Note) -> Option<bool> {
    match s {
        Strategy::Ours => Some(true),
        Strategy::Theirs => Some(false),
        Strategy::Newer => Some(o.updated_at >= t.updated_at),
        Strategy::KeepBoth => None,
    }
}
fn conflict(n: &Note, kind: ConflictKind, fields: Vec<&'static str>, res: &str) -> Conflict {
    Conflict {
        note_id: n.id,
        title: n.title.clone(),
        kind,
        fields,
        resolution: res.into(),
    }
}
/// Merges `theirs` into `ours`; inputs untouched, result re-imports as-is.
pub fn merge_libraries(
    base: Option<&Lib>,
    ours: &Lib,
    theirs: &Lib,
    s: Strategy,
) -> (Lib, MergeReport) {
    let empty = Lib::default();
    let base = base.unwrap_or(&empty);
    fn by_id(l: &Lib) -> BTreeMap<i64, &Note> {
        l.notes.iter().map(|n| (n.id, n)).collect()
    }
    let (b_map, o_map, t_map) = (by_id(base), by_id(ours), by_id(theirs));
    let ids: BTreeSet<i64> = b_map
        .keys()
        .chain(o_map.keys())
        .chain(t_map.keys())
        .copied()
        .collect();
    let mut out = Lib {
        folders: ours.folders.clone(),
        ..Lib::default()
    };
    let mut r = MergeReport::default();
    let mut copies: Vec<Note> = Vec::new();
    for id in ids {
        match (b_map.get(&id), o_map.get(&id), t_map.get(&id)) {
            (Some(b), Some(o), Some(t)) => {
                let (mut note, fname, copy) =
                    merge_note((base, b), (ours, o), (theirs, t), s, &mut r);
                note.folder_id = fname.map(|n| out.folder_id_or_create(&n));
                out.notes.push(note);
                if let Some(mut c) = copy {
                    c.folder_id = theirs
                        .folder_name(c.folder_id)
                        .map(|n| out.folder_id_or_create(n));
                    copies.push(c);
                }
            }
            (Some(b), Some(o), None) if same((base, b), (ours, o)) => r.deleted += 1,
            (Some(b), None, Some(t)) if same((base, b), (theirs, t)) => r.deleted += 1,
            (Some(_), Some(o), None) => del_vs_mod(&mut out, &mut r, s, ours, o, true),
            (Some(_), None, Some(t)) => del_vs_mod(&mut out, &mut r, s, theirs, t, false),
            (Some(_), None, None) => r.deleted += 1,
            (None, Some(o), None) => {
                adopt(&mut out, ours, o);
                r.unchanged += 1;
            }
            (None, None, Some(t)) => {
                adopt(&mut out, theirs, t);
                r.added += 1;
            }
            (None, Some(o), Some(t)) if same((ours, o), (theirs, t)) => {
                adopt(&mut out, ours, o);
                r.unchanged += 1;
            }
            (None, Some(o), Some(t)) => {
                let fields = [
                    ("title", o.title != t.title),
                    ("body", o.body != t.body),
                    ("folder", folder(ours, o) != folder(theirs, t)),
                    ("tags", o.tags != t.tags),
                    ("pinned", o.pinned != t.pinned),
                    ("archived", o.archived != t.archived),
                ]
                .into_iter()
                .filter(|(_, d)| *d)
                .map(|(n, _)| n)
                .collect();
                match winner(s, o, t) {
                    Some(true) => {
                        adopt(&mut out, ours, o);
                        r.conflicts
                            .push(conflict(o, ConflictKind::BothAdded, fields, "kept ours"));
                    }
                    Some(false) => {
                        adopt(&mut out, theirs, t);
                        r.updated += 1;
                        r.conflicts.push(conflict(
                            t,
                            ConflictKind::BothAdded,
                            fields,
                            "kept theirs",
                        ));
                    }
                    None => {
                        adopt(&mut out, ours, o);
                        let mut c = (*t).clone();
                        c.folder_id = theirs
                            .folder_name(t.folder_id)
                            .map(|n| out.folder_id_or_create(n));
                        copies.push(c);
                        r.conflicts.push(conflict(
                            o,
                            ConflictKind::BothAdded,
                            fields,
                            "kept both (theirs as conflict copy)",
                        ));
                    }
                }
            }
            (None, None, None) => unreachable!("id came from one of the maps"),
        }
    }
    let first_id = out.notes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
    for (next_id, mut copy) in (first_id..).zip(copies) {
        copy.id = next_id;
        if !copy.title.ends_with("(conflict copy)") {
            copy.title = format!("{} (conflict copy)", copy.title.trim_end());
        }
        out.notes.push(copy);
        r.added += 1;
    }
    out.notes.sort_by_key(|n| n.id);
    (out, r)
}
fn del_vs_mod(out: &mut Lib, r: &mut MergeReport, s: Strategy, lib: &Lib, m: &Note, ours: bool) {
    let keep = match s {
        Strategy::Ours => ours,
        Strategy::Theirs => !ours,
        Strategy::Newer | Strategy::KeepBoth => true,
    };
    if keep {
        adopt(out, lib, m);
    } else {
        r.deleted += 1;
    }
    let res = if keep {
        "kept modified note"
    } else {
        "accepted deletion"
    };
    r.conflicts
        .push(conflict(m, ConflictKind::DeleteVsModify, vec![], res));
}
/// Note present in all three: merged note, folder *name*, optional copy.
fn merge_note(
    b: (&Lib, &Note),
    o: (&Lib, &Note),
    t: (&Lib, &Note),
    s: Strategy,
    r: &mut MergeReport,
) -> (Note, Option<String>, Option<Note>) {
    let name = |x: (&Lib, &Note)| x.0.folder_name(x.1.folder_id).map(str::to_string);
    if same(b, t) {
        r.unchanged += 1;
        return (o.1.clone(), name(o), None);
    }
    if same(b, o) {
        r.updated += 1;
        return (t.1.clone(), name(t), None);
    }
    let mut merged = o.1.clone();
    let mut fields = Vec::new();
    let pick_ours = winner(s, o.1, t.1);
    macro_rules! field {
        ($name:literal, $get:expr, $set:expr) => {{
            let (bv, ov, tv) = ($get(b.1), $get(o.1), $get(t.1));
            if ov != tv && tv != bv {
                if ov == bv {
                    $set(&mut merged, tv);
                } else {
                    fields.push($name);
                    if pick_ours == Some(false) {
                        $set(&mut merged, tv);
                    }
                }
            }
        }};
    }
    field!("title", |n: &Note| n.title.clone(), |m: &mut Note, v| m
        .title =
        v);
    field!("body", |n: &Note| n.body.clone(), |m: &mut Note, v| m
        .body =
        v);
    field!("pinned", |n: &Note| n.pinned, |m: &mut Note, v| m.pinned =
        v);
    field!("archived", |n: &Note| n.archived, |m: &mut Note, v| m
        .archived =
        v);
    let (bf, of, tf) = (folder(b.0, b.1), folder(o.0, o.1), folder(t.0, t.1));
    let mut chosen = name(o);
    if of != tf && tf != bf {
        if of == bf {
            chosen = name(t);
        } else {
            fields.push("folder");
            if pick_ours == Some(false) {
                chosen = name(t);
            }
        }
    }
    merged.tags = merge_tags(&b.1.tags, &o.1.tags, &t.1.tags);
    merged.created_at = o.1.created_at.min(t.1.created_at);
    merged.updated_at = o.1.updated_at.max(t.1.updated_at);
    r.updated += 1;
    if fields.is_empty() {
        return (merged, chosen, None);
    }
    let (res, copy) = match pick_ours {
        Some(true) => ("kept ours for conflicting fields", None),
        Some(false) => ("kept theirs for conflicting fields", None),
        None => (
            "kept ours; theirs saved as conflict copy",
            Some(t.1.clone()),
        ),
    };
    r.conflicts
        .push(conflict(o.1, ConflictKind::BothModified, fields, res));
    (merged, chosen, copy)
}
