use aoki_notes_cli::{note_to_markdown, parse_markdown, slugify, Library, Note, Result};
use clap::{Parser, Subcommand};
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "aoki-notes",
    version,
    about = "Companion CLI for Aoki Notes: search, edit, and export your notes from the terminal",
    long_about = "Works directly on the JSON backup exported by the Aoki Notes Android app.\n\
                  Point --db (or $AOKI_NOTES_DB) at your backup file; a missing file starts empty."
)]
struct Cli {
    /// Path to the Aoki Notes JSON backup
    #[arg(long, env = "AOKI_NOTES_DB", default_value = "aoki-notes.json")]
    db: PathBuf,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List notes, pinned first
    List {
        /// Only notes in this folder
        #[arg(long)]
        folder: Option<String>,
        /// Only notes with this tag
        #[arg(long)]
        tag: Option<String>,
        /// Include archived notes
        #[arg(long)]
        archived: bool,
    },
    /// Search titles, bodies, and tags
    Search {
        query: String,
        #[arg(long)]
        archived: bool,
    },
    /// Print one note as Markdown
    Show { id: i64 },
    /// Add a note (body from --body, --file, or stdin)
    Add {
        #[arg(long)]
        title: String,
        #[arg(long)]
        body: Option<String>,
        /// Read the body from a Markdown file
        #[arg(long)]
        file: Option<PathBuf>,
        #[arg(long)]
        folder: Option<String>,
        /// Comma-separated tags
        #[arg(long, value_delimiter = ',')]
        tags: Vec<String>,
    },
    /// Pin or unpin a note
    Pin { id: i64 },
    /// Archive or restore a note
    Archive { id: i64 },
    /// Delete a note permanently
    Delete { id: i64 },
    /// List folders with note counts
    Folders,
    /// List all tags
    Tags,
    /// Export every note as a Markdown file with YAML front matter
    ExportMd {
        /// Output directory (created if needed)
        dir: PathBuf,
    },
    /// Import Markdown files from a directory
    ImportMd { dir: PathBuf },
    /// Library statistics
    Stats,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    let mut lib = Library::load(&cli.db)?;
    match cli.command {
        Command::List {
            folder,
            tag,
            archived,
        } => {
            let notes: Vec<&Note> = lib
                .search("", archived)
                .into_iter()
                .filter(|n| {
                    folder
                        .as_deref()
                        .is_none_or(|f| lib.folder_name(n.folder_id) == Some(f))
                })
                .filter(|n| {
                    tag.as_deref()
                        .is_none_or(|t| n.tags.iter().any(|x| x == &t.to_lowercase()))
                })
                .collect();
            print_notes(&lib, &notes);
        }
        Command::Search { query, archived } => {
            let notes = lib.search(&query, archived);
            if notes.is_empty() {
                println!("No notes match {query:?}.");
            } else {
                print_notes(&lib, &notes);
            }
        }
        Command::Show { id } => {
            let note =
                lib.notes.iter().find(|n| n.id == id).ok_or_else(|| {
                    aoki_notes_cli::Error::NotFound(format!("no note with id {id}"))
                })?;
            print!("{}", note_to_markdown(&lib, note));
        }
        Command::Add {
            title,
            body,
            file,
            folder,
            tags,
        } => {
            let body = match (body, file) {
                (Some(b), _) => b,
                (None, Some(path)) => fs::read_to_string(path)?,
                (None, None) => {
                    let mut buf = String::new();
                    std::io::stdin().read_to_string(&mut buf)?;
                    buf
                }
            };
            let id = lib.add_note(title, body.trim_end().to_string(), folder.as_deref(), tags);
            lib.save(&cli.db)?;
            println!("Added note {id}.");
        }
        Command::Pin { id } => {
            let note = lib.get_mut(id)?;
            note.pinned = !note.pinned;
            let pinned = note.pinned;
            lib.save(&cli.db)?;
            println!("Note {id} {}.", if pinned { "pinned" } else { "unpinned" });
        }
        Command::Archive { id } => {
            let note = lib.get_mut(id)?;
            note.archived = !note.archived;
            if note.archived {
                note.pinned = false;
            }
            let archived = note.archived;
            lib.save(&cli.db)?;
            println!(
                "Note {id} {}.",
                if archived { "archived" } else { "restored" }
            );
        }
        Command::Delete { id } => {
            let note = lib.delete(id)?;
            lib.save(&cli.db)?;
            println!("Deleted note {id} ({:?}).", note.title);
        }
        Command::Folders => {
            if lib.folders.is_empty() {
                println!("No folders.");
            }
            for folder in &lib.folders {
                let count = lib
                    .notes
                    .iter()
                    .filter(|n| n.folder_id == Some(folder.id))
                    .count();
                println!("{} ({count})", folder.name);
            }
        }
        Command::Tags => {
            let tags = lib.all_tags();
            if tags.is_empty() {
                println!("No tags.");
            } else {
                println!("{}", tags.join(", "));
            }
        }
        Command::ExportMd { dir } => {
            fs::create_dir_all(&dir)?;
            let mut written = 0;
            for note in &lib.notes {
                let name = format!("{}-{}.md", note.id, slugify(&note.title));
                fs::write(dir.join(name), note_to_markdown(&lib, note))?;
                written += 1;
            }
            println!("Exported {written} notes to {}.", dir.display());
        }
        Command::ImportMd { dir } => {
            let mut imported = 0;
            let mut entries: Vec<PathBuf> = fs::read_dir(&dir)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "md"))
                .collect();
            entries.sort();
            for path in entries {
                let text = fs::read_to_string(&path)?;
                let fallback = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().replace('-', " "))
                    .unwrap_or_else(|| "Untitled".to_string());
                let (title, body, folder, tags) = parse_markdown(&text, &fallback);
                lib.add_note(title, body, folder.as_deref(), tags);
                imported += 1;
            }
            lib.save(&cli.db)?;
            println!("Imported {imported} notes from {}.", dir.display());
        }
        Command::Stats => {
            let active = lib.notes.iter().filter(|n| !n.archived).count();
            let archived = lib.notes.len() - active;
            let pinned = lib.notes.iter().filter(|n| n.pinned).count();
            println!(
                "Notes:    {} ({active} active, {archived} archived, {pinned} pinned)",
                lib.notes.len()
            );
            println!("Folders:  {}", lib.folders.len());
            println!("Tags:     {}", lib.all_tags().len());
        }
    }
    Ok(())
}

fn print_notes(lib: &Library, notes: &[&Note]) {
    if notes.is_empty() {
        println!("No notes.");
        return;
    }
    for note in notes {
        let pin = if note.pinned { "📌 " } else { "" };
        let folder = lib
            .folder_name(note.folder_id)
            .map(|f| format!(" [{f}]"))
            .unwrap_or_default();
        let tags = if note.tags.is_empty() {
            String::new()
        } else {
            format!(
                " {}",
                note.tags
                    .iter()
                    .map(|t| format!("#{t}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            )
        };
        let title = if note.title.is_empty() {
            "Untitled"
        } else {
            &note.title
        };
        println!("{:>4}  {pin}{title}{folder}{tags}", note.id);
    }
}
