use clap::{Parser, Subcommand, ValueEnum};
use notely_cli::merge::{merge_libraries, ConflictKind, Strategy};
use notely_cli::search::Index;
use notely_cli::{analysis, export, note_to_markdown, parse_markdown, slugify};
use notely_cli::{Error, Library, Note, Result};
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "notely",
    version,
    about = "Companion CLI for Notely: search, edit, and export your notes from the terminal",
    long_about = "Works directly on the JSON backup exported by the Notely Android app.\n\
                  Point --db (or $NOTELY_DB) at your backup file; a missing file starts empty."
)]
struct Cli {
    /// Path to the Notely JSON backup
    #[arg(long, env = "NOTELY_DB", default_value = "notely.json")]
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
        /// Ranked full-text search (TF-IDF index; supports "phrases",
        /// -excluded, tag:dev, folder:Work, and prefix matching)
        #[arg(long)]
        ranked: bool,
        /// Maximum ranked results
        #[arg(long, default_value_t = 20)]
        limit: usize,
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
    /// Export every note to one self-contained HTML page
    ExportHtml { file: PathBuf },
    /// Export every note as CSV (RFC 4180)
    ExportCsv { file: PathBuf },
    /// Import notes from a CSV file with a header row
    ImportCsv { file: PathBuf },
    /// Merge another backup into this one (three-way with --base)
    Merge {
        /// The other backup JSON to merge in
        other: PathBuf,
        /// Common-ancestor backup for a three-way merge
        #[arg(long)]
        base: Option<PathBuf>,
        /// How conflicts resolve
        #[arg(long, value_enum, default_value_t = StrategyArg::Newer)]
        strategy: StrategyArg,
        /// Report what would happen without writing
        #[arg(long)]
        dry_run: bool,
    },
    /// Find exact and near-duplicate notes
    Dupes {
        /// Minimum token similarity, 0.0-1.0 (1.0 = exact only)
        #[arg(long, default_value_t = 0.85)]
        threshold: f64,
    },
    /// Check backup integrity (duplicate ids, orphan folders, ...)
    Check,
    /// Library statistics
    Stats,
}

#[derive(Clone, Copy, ValueEnum)]
enum StrategyArg {
    Ours,
    Theirs,
    Newer,
    KeepBoth,
}

impl From<StrategyArg> for Strategy {
    fn from(arg: StrategyArg) -> Strategy {
        match arg {
            StrategyArg::Ours => Strategy::Ours,
            StrategyArg::Theirs => Strategy::Theirs,
            StrategyArg::Newer => Strategy::Newer,
            StrategyArg::KeepBoth => Strategy::KeepBoth,
        }
    }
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
        Command::Search {
            query,
            archived,
            ranked,
            limit,
        } => {
            if ranked {
                let hits = Index::build(&lib).search(&lib, &query, archived, limit);
                if hits.is_empty() {
                    println!("No notes match {query:?}.");
                }
                for hit in hits {
                    let title = if hit.note.title.is_empty() {
                        "Untitled"
                    } else {
                        &hit.note.title
                    };
                    println!("{:>4}  [{:.2}] {title}", hit.note.id, hit.score);
                    if !hit.snippet.is_empty() {
                        println!("      {}", hit.snippet);
                    }
                }
            } else {
                let notes = lib.search(&query, archived);
                if notes.is_empty() {
                    println!("No notes match {query:?}.");
                } else {
                    print_notes(&lib, &notes);
                }
            }
        }
        Command::Show { id } => {
            let note = lib
                .notes
                .iter()
                .find(|n| n.id == id)
                .ok_or_else(|| notely_cli::Error::NotFound(format!("no note with id {id}")))?;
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
        Command::ExportHtml { file } => {
            fs::write(&file, export::library_to_html(&lib))?;
            println!("Exported {} notes to {}.", lib.notes.len(), file.display());
        }
        Command::ExportCsv { file } => {
            fs::write(&file, export::library_to_csv(&lib))?;
            println!("Exported {} notes to {}.", lib.notes.len(), file.display());
        }
        Command::ImportCsv { file } => {
            let text = fs::read_to_string(&file)?;
            let imported = export::import_csv(&mut lib, &text)?;
            lib.save(&cli.db)?;
            println!("Imported {imported} notes from {}.", file.display());
        }
        Command::Merge {
            other,
            base,
            strategy,
            dry_run,
        } => {
            let load_existing = |path: &PathBuf| -> Result<Library> {
                if !path.exists() {
                    return Err(Error::Invalid(format!("{} does not exist", path.display())));
                }
                Library::load(path)
            };
            let theirs = load_existing(&other)?;
            let base_lib = base.as_ref().map(load_existing).transpose()?;
            let outcome = merge_libraries(base_lib.as_ref(), &lib, &theirs, strategy.into());
            let report = &outcome.1;
            println!(
                "Merge: {} added, {} updated, {} deleted, {} unchanged, {} conflict(s).",
                report.added,
                report.updated,
                report.deleted,
                report.unchanged,
                report.conflicts.len()
            );
            for conflict in &report.conflicts {
                let kind = match conflict.kind {
                    ConflictKind::BothModified => "both modified",
                    ConflictKind::DeleteVsModify => "delete vs modify",
                    ConflictKind::BothAdded => "both added",
                };
                let fields = if conflict.fields.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", conflict.fields.join(", "))
                };
                println!(
                    "  conflict: note {} {:?} ({kind}){fields} -> {}",
                    conflict.note_id, conflict.title, conflict.resolution
                );
            }
            if dry_run {
                println!("Dry run: nothing written.");
            } else {
                let mut merged = outcome.0;
                merged.save(&cli.db)?;
                println!("Merged library written to {}.", cli.db.display());
            }
        }
        Command::Dupes { threshold } => {
            let groups = analysis::duplicates(&lib, threshold);
            if groups.is_empty() {
                println!("No duplicates at threshold {threshold:.2}.");
            }
            for group in groups {
                let kind = if group.exact { "exact" } else { "near" };
                let ids: Vec<String> = group.note_ids.iter().map(i64::to_string).collect();
                println!(
                    "{kind} duplicates ({:.0}% similar): notes {}",
                    group.similarity * 100.0,
                    ids.join(", ")
                );
            }
        }
        Command::Check => {
            let issues = analysis::validate(&lib);
            if issues.is_empty() {
                println!("OK: {} notes, no integrity problems.", lib.notes.len());
            } else {
                for issue in &issues {
                    println!("problem: {issue}");
                }
                return Err(Error::Invalid(format!(
                    "{} integrity problem(s)",
                    issues.len()
                )));
            }
        }
        Command::Stats => {
            let s = analysis::statistics(&lib);
            println!(
                "Notes:    {} ({} active, {} archived, {} pinned)",
                s.notes, s.active, s.archived, s.pinned
            );
            println!("Folders:  {}", s.folders);
            println!("Tags:     {}", s.tags);
            println!(
                "Words:    {} total, {:.1} avg, {} median, {} empty bodies",
                s.total_words, s.avg_words, s.median_words, s.empty_bodies
            );
            if let Some((id, title, words)) = &s.longest {
                println!("Longest:  note {id} {title:?} ({words} words)");
            }
            for (folder, count) in &s.per_folder {
                println!("  folder {folder}: {count}");
            }
            if !s.top_tags.is_empty() {
                let tags: Vec<String> = s
                    .top_tags
                    .iter()
                    .map(|(t, c)| format!("#{t} ({c})"))
                    .collect();
                println!("Top tags: {}", tags.join(", "));
            }
            for (month, count) in &s.per_month {
                println!("  created {month}: {count}");
            }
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
