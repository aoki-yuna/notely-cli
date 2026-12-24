//! Core library for `notely-cli`.
//!
//! The on-disk format is exactly the JSON backup produced by the
//! [Notely](https://github.com/aoki-yuna/notely) Android app
//! (`app: "notely"`, `version: 1`), so a backup exported from the phone
//! can be searched, edited, and re-imported from the terminal.

pub mod analysis;
pub mod export;
pub mod merge;
pub mod search;

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Folder {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Note {
    pub id: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default, rename = "folderId")]
    pub folder_id: Option<i64>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default, rename = "createdAt")]
    pub created_at: i64,
    #[serde(default, rename = "updatedAt")]
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Library {
    pub app: String,
    pub version: u32,
    #[serde(default, rename = "exportedAt")]
    pub exported_at: i64,
    #[serde(default)]
    pub folders: Vec<Folder>,
    #[serde(default)]
    pub notes: Vec<Note>,
}

impl Default for Library {
    fn default() -> Self {
        Library {
            app: "notely".to_string(),
            version: FORMAT_VERSION,
            exported_at: now_millis(),
            folders: Vec::new(),
            notes: Vec::new(),
        }
    }
}

pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Json(serde_json::Error),
    Invalid(String),
    NotFound(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Json(e) => write!(f, "invalid JSON: {e}"),
            Error::Invalid(m) => write!(f, "{m}"),
            Error::NotFound(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for Error {}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Json(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

impl Library {
    /// Loads a library from `path`. A missing file yields an empty library,
    /// so `add` works on a fresh path without an init step.
    pub fn load(path: &Path) -> Result<Library> {
        if !path.exists() {
            return Ok(Library::default());
        }
        let text = fs::read_to_string(path)?;
        let lib: Library = serde_json::from_str(&text)?;
        if lib.app != "notely" {
            return Err(Error::Invalid(format!(
                "{} is not a Notely backup (app = {:?})",
                path.display(),
                lib.app
            )));
        }
        if lib.version == 0 || lib.version > FORMAT_VERSION {
            return Err(Error::Invalid(format!(
                "unsupported backup version {}",
                lib.version
            )));
        }
        Ok(lib)
    }

    /// Writes atomically: serialize to a sibling temp file, then rename.
    pub fn save(&mut self, path: &Path) -> Result<()> {
        self.exported_at = now_millis();
        let text = serde_json::to_string_pretty(self)?;
        let tmp: PathBuf = path.with_extension("json.tmp");
        fs::write(&tmp, text)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn folder_name(&self, id: Option<i64>) -> Option<&str> {
        id.and_then(|fid| self.folders.iter().find(|f| f.id == fid))
            .map(|f| f.name.as_str())
    }

    /// Finds a folder by name (case-insensitive), creating it if needed.
    pub fn folder_id_or_create(&mut self, name: &str) -> i64 {
        if let Some(folder) = self
            .folders
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case(name))
        {
            return folder.id;
        }
        let id = self.folders.iter().map(|f| f.id).max().unwrap_or(0) + 1;
        self.folders.push(Folder {
            id,
            name: name.to_string(),
        });
        id
    }

    pub fn add_note(
        &mut self,
        title: String,
        body: String,
        folder: Option<&str>,
        tags: Vec<String>,
    ) -> i64 {
        let folder_id = folder.map(|name| self.folder_id_or_create(name));
        let id = self.notes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
        let now = now_millis();
        self.notes.push(Note {
            id,
            title,
            body,
            folder_id,
            tags: normalize_tags(tags),
            pinned: false,
            archived: false,
            created_at: now,
            updated_at: now,
        });
        id
    }

    pub fn get_mut(&mut self, id: i64) -> Result<&mut Note> {
        self.notes
            .iter_mut()
            .find(|n| n.id == id)
            .ok_or_else(|| Error::NotFound(format!("no note with id {id}")))
    }

    pub fn delete(&mut self, id: i64) -> Result<Note> {
        let pos = self
            .notes
            .iter()
            .position(|n| n.id == id)
            .ok_or_else(|| Error::NotFound(format!("no note with id {id}")))?;
        Ok(self.notes.remove(pos))
    }

    /// Case-insensitive search over title, body, and tags.
    /// Results are pinned-first, then most recently updated.
    pub fn search(&self, query: &str, include_archived: bool) -> Vec<&Note> {
        let q = query.to_lowercase();
        let mut hits: Vec<&Note> = self
            .notes
            .iter()
            .filter(|n| include_archived || !n.archived)
            .filter(|n| {
                q.is_empty()
                    || n.title.to_lowercase().contains(&q)
                    || n.body.to_lowercase().contains(&q)
                    || n.tags.iter().any(|t| t.contains(&q))
            })
            .collect();
        hits.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then(b.updated_at.cmp(&a.updated_at))
        });
        hits
    }

    pub fn all_tags(&self) -> Vec<String> {
        self.notes
            .iter()
            .flat_map(|n| n.tags.iter().cloned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}

pub fn normalize_tags(tags: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for tag in tags {
        let clean = tag.trim().trim_start_matches('#').to_lowercase();
        if !clean.is_empty() && seen.insert(clean.clone()) {
            out.push(clean);
        }
    }
    out
}

/// Filesystem-safe slug for Markdown export filenames.
pub fn slugify(title: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = true;
    for ch in title.chars() {
        if ch.is_alphanumeric() {
            slug.extend(ch.to_lowercase());
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        "untitled".to_string()
    } else {
        slug.chars()
            .take(60)
            .collect::<String>()
            .trim_end_matches('-')
            .to_string()
    }
}

/// Renders a note as Markdown with YAML front matter.
pub fn note_to_markdown(lib: &Library, note: &Note) -> String {
    let mut out = String::from("---\n");
    out.push_str(&format!("title: {}\n", yaml_scalar(&note.title)));
    if let Some(folder) = lib.folder_name(note.folder_id) {
        out.push_str(&format!("folder: {}\n", yaml_scalar(folder)));
    }
    if !note.tags.is_empty() {
        out.push_str(&format!("tags: [{}]\n", note.tags.join(", ")));
    }
    out.push_str(&format!("pinned: {}\n", note.pinned));
    out.push_str(&format!("archived: {}\n", note.archived));
    out.push_str(&format!("createdAt: {}\n", note.created_at));
    out.push_str(&format!("updatedAt: {}\n", note.updated_at));
    out.push_str("---\n\n");
    if !note.title.is_empty() {
        out.push_str(&format!("# {}\n\n", note.title));
    }
    out.push_str(note.body.trim_end());
    out.push('\n');
    out
}

fn yaml_scalar(value: &str) -> String {
    if value.contains([':', '#', '"', '\n']) || value.trim() != value {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        value.to_string()
    }
}

/// Parses a Markdown file with optional YAML front matter (as produced by
/// [`note_to_markdown`]) back into note fields.
pub fn parse_markdown(
    text: &str,
    fallback_title: &str,
) -> (String, String, Option<String>, Vec<String>) {
    let mut title = fallback_title.to_string();
    let mut folder = None;
    let mut tags = Vec::new();
    let mut body = text;

    if let Some(rest) = text.strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---") {
            let front = &rest[..end];
            body = rest[end + 4..].trim_start_matches('\n');
            for line in front.lines() {
                if let Some((key, value)) = line.split_once(':') {
                    let value = value.trim().trim_matches('"');
                    match key.trim() {
                        "title" if !value.is_empty() => title = value.to_string(),
                        "folder" if !value.is_empty() => folder = Some(value.to_string()),
                        "tags" => {
                            tags = value
                                .trim_matches(['[', ']'])
                                .split(',')
                                .map(|t| t.trim().to_string())
                                .collect();
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    // Drop the duplicated "# Title" heading written by note_to_markdown.
    let heading = format!("# {title}");
    let body = body
        .strip_prefix(&heading)
        .map(|rest| rest.trim_start_matches('\n'))
        .unwrap_or(body);
    (
        title,
        body.trim_end().to_string(),
        folder,
        normalize_tags(tags),
    )
}
