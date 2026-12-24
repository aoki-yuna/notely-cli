//! Ranked full-text search over an inverted index. Syntax: bare terms
//! (all must match; 3+ chars also prefix-match), `"phrases"`, `-excluded`,
//! `tag:dev`, `folder:Work`. TF-IDF, weights title ×3/tags ×2/body ×1.
use crate::{Library, Note};
use std::collections::HashMap;
pub fn tokenize(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}
#[derive(Debug, Default, PartialEq)]
pub struct Query {
    pub terms: Vec<String>,
    pub phrases: Vec<String>,
    pub excluded: Vec<String>,
    pub tags: Vec<String>,
    pub folders: Vec<String>,
}
pub fn parse_query(input: &str) -> Query {
    let mut q = Query::default();
    for (i, segment) in input.split('"').enumerate() {
        if i % 2 == 1 {
            let phrase = segment.trim().to_lowercase();
            if !phrase.is_empty() {
                q.phrases.push(phrase);
            }
            continue;
        }
        for word in segment.split_whitespace() {
            let w = word.to_lowercase();
            if let Some(v) = w.strip_prefix("tag:") {
                q.tags.push(v.trim_start_matches('#').into());
            } else if let Some(v) = w.strip_prefix("folder:") {
                q.folders.push(v.into());
            } else if let Some(v) = w.strip_prefix('-') {
                q.excluded.extend(tokenize(v));
            } else {
                q.terms.extend(tokenize(&w));
            }
        }
    }
    q
}
#[derive(Debug, Clone)]
pub struct Hit<'a> {
    pub note: &'a Note,
    pub score: f64,
    pub snippet: String,
}
/// Inverted index: token -> (note index, weighted term frequency).
pub struct Index {
    postings: HashMap<String, Vec<(usize, f64)>>,
    doc_count: usize,
}
impl Index {
    pub fn build(lib: &Library) -> Index {
        let mut postings: HashMap<String, Vec<(usize, f64)>> = HashMap::new();
        for (idx, note) in lib.notes.iter().enumerate() {
            let mut tf: HashMap<String, f64> = HashMap::new();
            for (text, weight) in [(&note.title, 3.0), (&note.body, 1.0)] {
                tokenize(text)
                    .into_iter()
                    .for_each(|t| *tf.entry(t).or_default() += weight);
            }
            for tag in &note.tags {
                tokenize(tag)
                    .into_iter()
                    .for_each(|t| *tf.entry(t).or_default() += 2.0);
            }
            tf.into_iter()
                .for_each(|(t, w)| postings.entry(t).or_default().push((idx, w)));
        }
        Index {
            postings,
            doc_count: lib.notes.len(),
        }
    }
    /// Ranked hits, best first; ties break pinned, then newest.
    pub fn search<'a>(
        &self,
        lib: &'a Library,
        query: &str,
        archived: bool,
        limit: usize,
    ) -> Vec<Hit<'a>> {
        let q = parse_query(query);
        let mut scores: HashMap<usize, f64> = HashMap::new();
        let mut matched: HashMap<usize, usize> = HashMap::new();
        for term in &q.terms {
            let mut per_doc: HashMap<usize, f64> = HashMap::new();
            for (token, docs) in &self.postings {
                let factor = if token == term {
                    1.0
                } else if term.chars().count() >= 3 && token.starts_with(term.as_str()) {
                    0.5
                } else {
                    continue;
                };
                let idf = (1.0 + self.doc_count as f64 / docs.len().max(1) as f64).ln();
                for &(idx, tf) in docs {
                    *per_doc.entry(idx).or_default() += factor * (1.0 + tf.ln()) * idf;
                }
            }
            for (idx, score) in per_doc {
                *scores.entry(idx).or_default() += score;
                *matched.entry(idx).or_default() += 1;
            }
        }
        if q.terms.is_empty() {
            (0..lib.notes.len()).for_each(|i| {
                scores.entry(i).or_default();
            });
        }
        let mut hits = Vec::new();
        for (idx, mut score) in scores {
            let note = &lib.notes[idx];
            let folder = lib.folder_name(note.folder_id).map(str::to_lowercase);
            if matched.get(&idx).copied().unwrap_or(0) < q.terms.len()
                || (note.archived && !archived)
                || !q.tags.iter().all(|t| note.tags.contains(t))
                || !q
                    .folders
                    .iter()
                    .all(|f| folder.as_deref() == Some(f.as_str()))
            {
                continue;
            }
            let haystack = format!("{} {}", note.title, note.body).to_lowercase();
            if q.excluded.iter().any(|t| tokenize(&haystack).contains(t))
                || q.phrases.iter().any(|p| !haystack.contains(p.as_str()))
            {
                continue;
            }
            score += 2.0 * q.phrases.len() as f64 + if note.pinned { 0.25 } else { 0.0 };
            hits.push(Hit {
                note,
                score,
                snippet: snippet(note, &q),
            });
        }
        hits.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(b.note.pinned.cmp(&a.note.pinned))
                .then(b.note.updated_at.cmp(&a.note.updated_at))
        });
        hits.truncate(limit);
        hits
    }
}
/// One-line context around the first query term in the body.
pub fn snippet(note: &Note, q: &Query) -> String {
    let body = note.body.trim();
    let collapse = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    if body.is_empty() {
        return String::new();
    }
    let lower = body.to_lowercase();
    let Some(pos) = q
        .terms
        .iter()
        .chain(&q.phrases)
        .filter_map(|t| lower.find(t.as_str()))
        .min()
    else {
        let first = collapse(body.lines().next().unwrap_or(""));
        return if first.chars().count() > 100 {
            format!("{}…", first.chars().take(100).collect::<String>())
        } else {
            first
        };
    };
    // Lowercasing can shift byte offsets; clamp to char boundaries.
    let mut start = pos.saturating_sub(40);
    while start > 0 && !body.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (pos + 80).min(body.len());
    while end < body.len() && !body.is_char_boundary(end) {
        end += 1;
    }
    let mut out = collapse(&body[start..end]);
    if start > 0 {
        out = format!("…{out}");
    }
    if end < body.len() {
        out.push('…');
    }
    out
}
