//! HTML/CSV export and CSV import. CSV is RFC 4180 (quotes, commas and
//! newlines round-trip; tags join with `;`). HTML renders a safe Markdown
//! subset: raw HTML is escaped, only http/https/mailto links anchor.
use crate::{normalize_tags, Error, Library, Note, Result};
pub fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
fn inline(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        let mut handled = false;
        for (mark, tag) in [("**", "strong"), ("*", "em"), ("`", "code")] {
            if let Some(inner) = rest.strip_prefix(mark) {
                if let Some(end) = inner.find(mark) {
                    let content = if tag == "code" {
                        html_escape(&inner[..end])
                    } else {
                        inline(&inner[..end])
                    };
                    out.push_str(&format!("<{tag}>{content}</{tag}>"));
                    rest = &inner[end + mark.len()..];
                    handled = true;
                    break;
                }
            }
        }
        if handled {
            continue;
        }
        if let Some(link) = rest.strip_prefix('[') {
            if let Some((label, tail)) = link.split_once("](") {
                if let Some((url, after)) = tail.split_once(')') {
                    if ["https://", "http://", "mailto:"]
                        .iter()
                        .any(|p| url.starts_with(p))
                    {
                        out.push_str(&format!(
                            "<a href=\"{}\">{}</a>",
                            html_escape(url),
                            html_escape(label)
                        ));
                    } else {
                        out.push_str(&html_escape(&format!("[{label}]({url})")));
                    }
                    rest = after;
                    continue;
                }
            }
        }
        let ch = rest.chars().next().unwrap();
        out.push_str(&html_escape(&ch.to_string()));
        rest = &rest[ch.len_utf8()..];
    }
    out
}
/// Block subset: headings, lists, blockquotes, fenced code, rules, paras.
pub fn markdown_to_html(md: &str) -> String {
    let mut out = String::new();
    let mut lines = md.lines().peekable();
    while let Some(line) = lines.next() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        } else if t.starts_with("```") {
            let mut code = String::new();
            for l in lines.by_ref() {
                if l.trim().starts_with("```") {
                    break;
                }
                code.push_str(l);
                code.push('\n');
            }
            out.push_str(&format!(
                "<pre><code>{}</code></pre>\n",
                html_escape(code.trim_end())
            ));
        } else if t.starts_with('#') && t.trim_start_matches('#').starts_with(' ') {
            let level = t.chars().take_while(|c| *c == '#').count().min(6);
            out.push_str(&format!(
                "<h{level}>{}</h{level}>\n",
                inline(t[level..].trim())
            ));
        } else if ["---", "***", "___"].contains(&t) {
            out.push_str("<hr>\n");
        } else if t.starts_with("- ") || t.starts_with("* ") {
            out.push_str("<ul>\n");
            let mut item = Some(t);
            while let Some(it) = item {
                out.push_str(&format!("<li>{}</li>\n", inline(it[2..].trim())));
                item = lines
                    .next_if(|l| {
                        let l = l.trim();
                        l.starts_with("- ") || l.starts_with("* ")
                    })
                    .map(str::trim);
            }
            out.push_str("</ul>\n");
        } else if let Some(quote) = t.strip_prefix("> ") {
            out.push_str(&format!("<blockquote>{}</blockquote>\n", inline(quote)));
        } else {
            let mut para = t.to_string();
            while let Some(next) = lines.next_if(|l| !l.trim().is_empty()) {
                para.push(' ');
                para.push_str(next.trim());
            }
            out.push_str(&format!("<p>{}</p>\n", inline(&para)));
        }
    }
    out
}
/// One self-contained HTML page: index, then each note as an article.
pub fn library_to_html(lib: &Library) -> String {
    fn title(n: &Note) -> &str {
        if n.title.is_empty() {
            "Untitled"
        } else {
            &n.title
        }
    }
    let mut out = String::from("<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\n\
        <title>Notely export</title><style>body{font-family:system-ui;max-width:44em;margin:2em auto;\
        padding:0 1em;line-height:1.5}article{border-top:1px solid #ccc;padding:1em 0}\
        .meta{color:#666;font-size:.9em}</style></head><body>\n<h1>Notely export</h1>\n<ul>\n");
    for n in &lib.notes {
        out.push_str(&format!(
            "<li><a href=\"#note-{}\">{}</a></li>\n",
            n.id,
            html_escape(title(n))
        ));
    }
    out.push_str("</ul>\n");
    for n in &lib.notes {
        let mut meta: Vec<String> = lib
            .folder_name(n.folder_id)
            .map(html_escape)
            .into_iter()
            .collect();
        meta.extend(n.tags.iter().map(|t| format!("#{}", html_escape(t))));
        if n.pinned {
            meta.push("pinned".into());
        }
        if n.archived {
            meta.push("archived".into());
        }
        out.push_str(&format!(
            "<article id=\"note-{}\"><h2>{}</h2><p class=\"meta\">{}</p>\n{}</article>\n",
            n.id,
            html_escape(title(n)),
            meta.join(" · "),
            markdown_to_html(&n.body)
        ));
    }
    out.push_str("</body></html>\n");
    out
}
fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.into()
    }
}
pub fn library_to_csv(lib: &Library) -> String {
    let mut out = String::from("id,title,body,folder,tags,pinned,archived,createdAt,updatedAt\n");
    for n in &lib.notes {
        let row = [
            n.id.to_string(),
            n.title.clone(),
            n.body.clone(),
            lib.folder_name(n.folder_id).unwrap_or("").into(),
            n.tags.join(";"),
            n.pinned.to_string(),
            n.archived.to_string(),
            n.created_at.to_string(),
            n.updated_at.to_string(),
        ];
        out.push_str(
            &row.iter()
                .map(|f| csv_field(f))
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push('\n');
    }
    out
}
/// RFC 4180 parser: quoted fields may hold commas, `""`, and newlines.
pub fn parse_csv(text: &str) -> Result<Vec<Vec<String>>> {
    let (mut rows, mut row, mut field, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' if quoted => quoted = false,
            '"' if field.is_empty() => quoted = true,
            ',' if !quoted => row.push(std::mem::take(&mut field)),
            '\n' if !quoted => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            '\r' if !quoted => {}
            _ => field.push(ch),
        }
    }
    if quoted {
        return Err(Error::Invalid("unterminated quoted CSV field".into()));
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    Ok(rows
        .into_iter()
        .filter(|r| r.iter().any(|f| !f.is_empty()))
        .collect())
}
/// Imports CSV (header required, `title` mandatory, rest optional).
/// Fresh ids; timestamps preserved when present. Returns import count.
pub fn import_csv(lib: &mut Library, text: &str) -> Result<usize> {
    let rows = parse_csv(text)?;
    let Some((header, data)) = rows.split_first() else {
        return Err(Error::Invalid("empty CSV".into()));
    };
    let col = |name: &str| {
        header
            .iter()
            .position(|h| h.trim().eq_ignore_ascii_case(name))
    };
    let title_col = col("title").ok_or_else(|| Error::Invalid("CSV has no title column".into()))?;
    fn get<'a>(header: &[String], row: &'a [String], name: &str) -> &'a str {
        header
            .iter()
            .position(|h| h.trim().eq_ignore_ascii_case(name))
            .and_then(|i| row.get(i))
            .map_or("", String::as_str)
    }
    for row in data {
        let folder = get(header, row, "folder");
        let folder_id = (!folder.is_empty()).then(|| lib.folder_id_or_create(folder));
        let num = |name: &str| get(header, row, name).trim().parse::<i64>().unwrap_or(0);
        let now = crate::now_millis();
        let (created, updated) = (num("createdAt"), num("updatedAt"));
        lib.notes.push(Note {
            id: lib.notes.iter().map(|n| n.id).max().unwrap_or(0) + 1,
            title: row.get(title_col).cloned().unwrap_or_default(),
            body: get(header, row, "body").into(),
            folder_id,
            tags: normalize_tags(
                get(header, row, "tags")
                    .split(';')
                    .map(str::to_string)
                    .collect(),
            ),
            pinned: get(header, row, "pinned").eq_ignore_ascii_case("true"),
            archived: get(header, row, "archived").eq_ignore_ascii_case("true"),
            created_at: if created > 0 { created } else { now },
            updated_at: if updated > 0 { updated } else { now },
        });
    }
    Ok(data.len())
}
