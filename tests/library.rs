use aoki_notes_cli::{note_to_markdown, parse_markdown, slugify, Library};

fn sample() -> Library {
    let mut lib = Library::default();
    lib.add_note(
        "Trip to Fukuoka".into(),
        "# Plan\n- ramen\n- canal city".into(),
        Some("Travel"),
        vec!["travel".into(), "Food".into()],
    );
    lib.add_note(
        "Kotlin coroutines".into(),
        "Flow is cold by default.".into(),
        None,
        vec!["dev".into(), "kotlin".into()],
    );
    lib
}

#[test]
fn search_matches_title_body_and_tags() {
    let lib = sample();
    assert_eq!(lib.search("fukuoka", false).len(), 1);
    assert_eq!(lib.search("FLOW", false).len(), 1);
    assert_eq!(lib.search("kotlin", false).len(), 1);
    assert_eq!(lib.search("missing", false).len(), 0);
}

#[test]
fn archived_notes_hidden_unless_requested() {
    let mut lib = sample();
    lib.notes[0].archived = true;
    assert_eq!(lib.search("", false).len(), 1);
    assert_eq!(lib.search("", true).len(), 2);
}

#[test]
fn pinned_notes_sort_first() {
    let mut lib = sample();
    lib.notes[0].pinned = true;
    lib.notes[0].updated_at = 1;
    lib.notes[1].updated_at = 999;
    assert_eq!(lib.search("", false)[0].title, "Trip to Fukuoka");
}

#[test]
fn folders_are_reused_case_insensitively() {
    let mut lib = sample();
    lib.add_note("Again".into(), String::new(), Some("travel"), vec![]);
    assert_eq!(lib.folders.len(), 1);
}

#[test]
fn tags_normalize_and_dedupe() {
    let mut lib = Library::default();
    lib.add_note(
        "x".into(),
        String::new(),
        None,
        vec!["#Dev".into(), "dev".into(), " Kotlin ".into()],
    );
    assert_eq!(lib.notes[0].tags, vec!["dev", "kotlin"]);
}

#[test]
fn markdown_round_trip() {
    let lib = sample();
    let note = &lib.notes[0];
    let md = note_to_markdown(&lib, note);
    assert!(md.contains("folder: Travel"));
    let (title, body, folder, tags) = parse_markdown(&md, "fallback");
    assert_eq!(title, "Trip to Fukuoka");
    assert_eq!(body, "# Plan\n- ramen\n- canal city");
    assert_eq!(folder.as_deref(), Some("Travel"));
    assert_eq!(tags, vec!["travel", "food"]);
}

#[test]
fn plain_markdown_without_front_matter() {
    let (title, body, folder, tags) = parse_markdown("just text", "My Note");
    assert_eq!(title, "My Note");
    assert_eq!(body, "just text");
    assert!(folder.is_none());
    assert!(tags.is_empty());
}

#[test]
fn slugify_is_filesystem_safe() {
    assert_eq!(slugify("Trip to Fukuoka!"), "trip-to-fukuoka");
    assert_eq!(slugify("  --  "), "untitled");
    assert_eq!(slugify("青木 結菜"), "青木-結菜");
}

#[test]
fn json_round_trip_matches_android_format() {
    let lib = sample();
    let json = serde_json::to_string(&lib).unwrap();
    assert!(json.contains("\"folderId\""));
    assert!(json.contains("\"createdAt\""));
    let back: Library = serde_json::from_str(&json).unwrap();
    assert_eq!(lib.notes.len(), back.notes.len());
    assert_eq!(lib.notes[0].title, back.notes[0].title);
}

#[test]
fn load_rejects_foreign_json() {
    let dir = std::env::temp_dir().join("aoki-notes-cli-test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("foreign.json");
    std::fs::write(&path, r#"{"app":"other","version":1,"notes":[]}"#).unwrap();
    assert!(Library::load(&path).is_err());
    let missing = dir.join("does-not-exist.json");
    assert_eq!(Library::load(&missing).unwrap().notes.len(), 0);
}
