use notely_cli::analysis::{duplicates, month_of, statistics, validate};
use notely_cli::export::{
    import_csv, library_to_csv, library_to_html, markdown_to_html, parse_csv,
};
use notely_cli::merge::{merge_libraries, ConflictKind, Strategy};
use notely_cli::search::{parse_query, tokenize, Index};
use notely_cli::Library;

fn lib_with(notes: &[(&str, &str)]) -> Library {
    let mut lib = Library::default();
    for (title, body) in notes {
        lib.add_note(title.to_string(), body.to_string(), None, vec![]);
    }
    lib
}

#[test]
fn merge_takes_one_sided_changes_and_additions() {
    let base = lib_with(&[("A", "one"), ("B", "two")]);
    let mut ours = base.clone();
    ours.notes[0].body = "one edited".into();
    let mut theirs = base.clone();
    theirs.notes[1].title = "B renamed".into();
    theirs.add_note("C".into(), "three".into(), Some("New"), vec![]);
    let out = merge_libraries(Some(&base), &ours, &theirs, Strategy::Newer);
    assert!(out.1.conflicts.is_empty());
    assert_eq!(out.0.notes.len(), 3);
    assert_eq!(out.0.notes[0].body, "one edited");
    assert_eq!(out.0.notes[1].title, "B renamed");
    assert_eq!(out.0.folder_name(out.0.notes[2].folder_id), Some("New"));
    assert_eq!(out.1.added, 1);
}

#[test]
fn merge_conflict_strategies() {
    let base = lib_with(&[("A", "one")]);
    let mut ours = base.clone();
    ours.notes[0].body = "ours".into();
    ours.notes[0].updated_at = 100;
    let mut theirs = base.clone();
    theirs.notes[0].body = "theirs".into();
    theirs.notes[0].updated_at = 200;
    let newer = merge_libraries(Some(&base), &ours, &theirs, Strategy::Newer);
    assert_eq!(newer.0.notes[0].body, "theirs");
    assert_eq!(newer.1.conflicts[0].kind, ConflictKind::BothModified);
    assert_eq!(newer.1.conflicts[0].fields, vec!["body"]);
    let ours_wins = merge_libraries(Some(&base), &ours, &theirs, Strategy::Ours);
    assert_eq!(ours_wins.0.notes[0].body, "ours");
    let both = merge_libraries(Some(&base), &ours, &theirs, Strategy::KeepBoth);
    assert_eq!(both.0.notes.len(), 2);
    assert_eq!(both.0.notes[0].body, "ours");
    assert_eq!(both.0.notes[1].body, "theirs");
    assert!(both.0.notes[1].title.ends_with("(conflict copy)"));
    assert_ne!(both.0.notes[0].id, both.0.notes[1].id);
}

#[test]
fn merge_deletions_and_delete_vs_modify() {
    let base = lib_with(&[("A", "one"), ("B", "two"), ("C", "three")]);
    let mut ours = base.clone();
    ours.delete(1).unwrap(); // A deleted, unchanged in theirs
    ours.delete(2).unwrap(); // B deleted, modified in theirs
    let mut theirs = base.clone();
    theirs.notes[1].body = "two edited".into();
    let out = merge_libraries(Some(&base), &ours, &theirs, Strategy::Newer);
    let titles: Vec<_> = out.0.notes.iter().map(|n| n.title.as_str()).collect();
    assert_eq!(titles, vec!["B", "C"]);
    assert_eq!(out.1.deleted, 1);
    assert_eq!(out.1.conflicts[0].kind, ConflictKind::DeleteVsModify);
    // Siding with the deleter (ours) accepts the deletion instead.
    let out = merge_libraries(Some(&base), &ours, &theirs, Strategy::Ours);
    assert_eq!(out.0.notes.len(), 1);
}

#[test]
fn merge_tags_set_merge_and_folder_by_name() {
    let mut base = Library::default();
    base.add_note(
        "A".into(),
        "x".into(),
        Some("Work"),
        vec!["a".into(), "b".into()],
    );
    let mut ours = base.clone();
    ours.notes[0].tags = vec!["a".into(), "c".into()]; // removed b, added c
    let mut theirs = Library::default();
    // Same folder name, different id space, plus a new tag.
    theirs.add_note(
        "A".into(),
        "x".into(),
        Some("Other"),
        vec!["a".into(), "b".into(), "d".into()],
    );
    theirs.notes[0].folder_id = Some(theirs.folder_id_or_create("work"));
    let out = merge_libraries(Some(&base), &ours, &theirs, Strategy::Newer);
    assert_eq!(out.0.notes[0].tags, vec!["a", "c", "d"]);
    assert_eq!(out.0.folders.len(), 1);
}

#[test]
fn merge_without_base_unions_and_flags_both_added() {
    let ours = lib_with(&[("A", "ours version")]);
    let mut theirs = lib_with(&[("A", "theirs version")]);
    theirs.add_note("B".into(), "new".into(), None, vec![]);
    theirs.notes[1].id = 7;
    let out = merge_libraries(None, &ours, &theirs, Strategy::KeepBoth);
    assert_eq!(out.0.notes.len(), 3);
    assert_eq!(out.1.conflicts[0].kind, ConflictKind::BothAdded);
    // Identical two-way merge is conflict-free.
    let same = merge_libraries(None, &ours, &ours.clone(), Strategy::Newer);
    assert!(same.1.conflicts.is_empty());
    assert_eq!(same.0.notes.len(), 1);
}

#[test]
fn ranked_search_scores_title_over_body_and_prefix_matches() {
    let lib = lib_with(&[
        ("Kotlin coroutines", "structured concurrency"),
        ("Groceries", "kotlin kotlin shopping list"),
        ("Travel", "trains and ramen"),
    ]);
    let index = Index::build(&lib);
    let hits = index.search(&lib, "kotlin", false, 10);
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].note.title, "Kotlin coroutines");
    assert!(hits[0].score > hits[1].score);
    assert_eq!(index.search(&lib, "kot", false, 10).len(), 2); // prefix
    assert_eq!(index.search(&lib, "kotlin ramen", false, 10).len(), 0); // AND
    assert_eq!(index.search(&lib, "kotlin", false, 1).len(), 1); // limit
}

#[test]
fn ranked_search_query_syntax() {
    let mut lib = Library::default();
    lib.add_note(
        "Trip plan".into(),
        "canal city ramen tour".into(),
        Some("Travel"),
        vec!["food".into()],
    );
    lib.add_note(
        "Work notes".into(),
        "canal city budget review".into(),
        Some("Work"),
        vec!["dev".into()],
    );
    let index = Index::build(&lib);
    assert_eq!(index.search(&lib, "\"canal city\"", false, 10).len(), 2);
    assert_eq!(index.search(&lib, "\"city canal\"", false, 10).len(), 0);
    assert_eq!(index.search(&lib, "canal -budget", false, 10).len(), 1);
    assert_eq!(
        index.search(&lib, "canal tag:food", false, 10)[0]
            .note
            .title,
        "Trip plan"
    );
    assert_eq!(
        index.search(&lib, "canal folder:work", false, 10)[0]
            .note
            .title,
        "Work notes"
    );
    let q = parse_query("a \"b c\" -d tag:x folder:y");
    assert_eq!(q.terms, vec!["a"]);
    assert_eq!(q.phrases, vec!["b c"]);
    assert_eq!(q.excluded, vec!["d"]);
    assert_eq!(
        tokenize("Hello, #Rust-lang!"),
        vec!["hello", "rust", "lang"]
    );
    let hits = index.search(&lib, "ramen", false, 10);
    assert!(hits[0].snippet.contains("ramen"));
}

#[test]
fn html_export_escapes_and_renders_markdown() {
    let html = markdown_to_html(
        "# Title\n\n- **bold** item\n- `code`\n\n> quote\n\n<script>alert(1)</script>",
    );
    assert!(html.contains("<h1>Title</h1>"));
    assert!(html.contains("<li><strong>bold</strong> item</li>"));
    assert!(html.contains("<code>code</code>"));
    assert!(html.contains("&lt;script&gt;"));
    assert!(!html.contains("<script>"));
    let link = markdown_to_html("[ok](https://example.com) [bad](javascript:alert(1))");
    assert!(link.contains("<a href=\"https://example.com\">ok</a>"));
    assert!(!link.contains("href=\"javascript:"));
    let mut lib = lib_with(&[("A <B>", "body")]);
    lib.notes[0].tags = vec!["x".into()];
    let page = library_to_html(&lib);
    assert!(page.contains("A &lt;B&gt;"));
    assert!(page.contains("#x"));
}

#[test]
fn csv_round_trip_with_quoting() {
    let mut lib = Library::default();
    lib.add_note(
        "Hello, \"world\"".into(),
        "line one\nline, two".into(),
        Some("Work"),
        vec!["a".into(), "b".into()],
    );
    lib.notes[0].pinned = true;
    let csv = library_to_csv(&lib);
    let mut back = Library::default();
    assert_eq!(import_csv(&mut back, &csv).unwrap(), 1);
    assert_eq!(back.notes[0].title, "Hello, \"world\"");
    assert_eq!(back.notes[0].body, "line one\nline, two");
    assert_eq!(back.notes[0].tags, vec!["a", "b"]);
    assert!(back.notes[0].pinned);
    assert_eq!(back.folder_name(back.notes[0].folder_id), Some("Work"));
    assert!(parse_csv("\"unterminated").is_err());
    assert!(import_csv(&mut back, "body only\nx").is_err());
    // Minimal CSV: title column only.
    assert_eq!(import_csv(&mut back, "title\nSolo\n").unwrap(), 1);
}

#[test]
fn duplicates_exact_and_near() {
    let lib = lib_with(&[
        ("Shopping", "milk eggs bread butter cheese"),
        ("Shopping", "milk eggs bread butter cheese"),
        ("Shopping list", "milk eggs bread butter yogurt"),
        ("Unique", "quantum entanglement lecture notes"),
        ("Empty", ""),
        ("Also empty", ""),
    ]);
    let groups = duplicates(&lib, 0.6);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].note_ids, vec![1, 2, 3]);
    assert!(!groups[0].exact);
    let exact = duplicates(&lib, 1.0);
    assert_eq!(exact.len(), 1);
    assert_eq!(exact[0].note_ids, vec![1, 2]);
    assert!(exact[0].exact);
    assert_eq!(exact[0].similarity, 1.0);
}

#[test]
fn statistics_and_validation() {
    let mut lib = Library::default();
    lib.add_note(
        "One".into(),
        "two three four".into(),
        Some("Work"),
        vec!["dev".into()],
    );
    lib.add_note(
        "Two".into(),
        "".into(),
        None,
        vec!["dev".into(), "rust".into()],
    );
    lib.notes[0].created_at = 1_766_534_400_000; // 2025-12-24 UTC
    lib.notes[1].created_at = 1_766_534_400_000;
    lib.notes[1].archived = true;
    let s = statistics(&lib);
    assert_eq!((s.notes, s.active, s.archived), (2, 1, 1));
    assert_eq!(s.total_words, 5);
    assert_eq!(s.empty_bodies, 1);
    assert_eq!(s.top_tags[0], ("dev".to_string(), 2));
    assert_eq!(s.per_month, vec![("2025-12".to_string(), 2)]);
    assert_eq!(month_of(0), "1970-01");
    assert!(validate(&lib).is_empty());
    lib.notes[1].id = lib.notes[0].id;
    lib.notes[1].folder_id = Some(99);
    lib.notes[1].pinned = true;
    let issues = validate(&lib);
    assert_eq!(issues.len(), 3, "{issues:?}");
}
