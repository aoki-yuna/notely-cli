//! Duplicate detection, statistics, and integrity checks.
use crate::search::tokenize;
use crate::Library;
use std::collections::{BTreeMap, BTreeSet, HashMap};
#[derive(Debug, Clone, PartialEq)]
pub struct DupeGroup {
    pub note_ids: Vec<i64>,
    /// Lowest pairwise similarity in the group (1.0 = exact copies).
    pub similarity: f64,
    pub exact: bool,
}
/// Groups exact copies (normalized title+body) and near-duplicates whose
/// token-set Jaccard similarity reaches `threshold` (0.0–1.0). O(n²)
/// pairwise comparison; fine for personal libraries.
pub fn duplicates(lib: &Library, threshold: f64) -> Vec<DupeGroup> {
    let threshold = threshold.clamp(0.0, 1.0);
    let norm = |s: &str| {
        s.to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let keys: Vec<String> = lib
        .notes
        .iter()
        .map(|n| format!("{}\n{}", norm(&n.title), norm(&n.body)))
        .collect();
    let sets: Vec<BTreeSet<String>> = lib
        .notes
        .iter()
        .map(|n| {
            tokenize(&format!("{} {}", n.title, n.body))
                .into_iter()
                .collect()
        })
        .collect();
    // Union-find over note indices.
    let mut parent: Vec<usize> = (0..lib.notes.len()).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut sims: HashMap<(usize, usize), f64> = HashMap::new();
    for i in 0..lib.notes.len() {
        for j in i + 1..lib.notes.len() {
            if keys[i].trim().is_empty() && keys[j].trim().is_empty() {
                continue;
            }
            let sim = if keys[i] == keys[j] {
                1.0
            } else {
                let (a, b) = (&sets[i], &sets[j]);
                if a.is_empty() || b.is_empty() {
                    0.0
                } else {
                    a.intersection(b).count() as f64 / a.union(b).count() as f64
                }
            };
            if sim >= threshold && sim > 0.0 {
                sims.insert((i, j), sim);
                let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
                if ri != rj {
                    parent[rj] = ri;
                }
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..lib.notes.len() {
        let root = find(&mut parent, i);
        groups.entry(root).or_default().push(i);
    }
    let sims = &sims;
    let mut out: Vec<DupeGroup> = groups
        .into_values()
        .filter(|g| g.len() > 1)
        .map(|g| {
            let similarity = g
                .iter()
                .enumerate()
                .flat_map(|(a, &i)| {
                    g[a + 1..]
                        .iter()
                        .filter_map(move |&j| sims.get(&(i.min(j), i.max(j))).copied())
                })
                .fold(1.0_f64, f64::min);
            DupeGroup {
                exact: g.iter().all(|&i| keys[i] == keys[g[0]]),
                note_ids: g.iter().map(|&i| lib.notes[i].id).collect(),
                similarity,
            }
        })
        .collect();
    out.sort_by_key(|g| g.note_ids[0]);
    out
}
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stats {
    pub notes: usize,
    pub active: usize,
    pub archived: usize,
    pub pinned: usize,
    pub folders: usize,
    pub tags: usize,
    pub total_words: usize,
    pub avg_words: f64,
    pub median_words: usize,
    pub empty_bodies: usize,
    pub longest: Option<(i64, String, usize)>,
    pub per_folder: Vec<(String, usize)>,
    pub top_tags: Vec<(String, usize)>,
    /// Notes created per UTC month, `("2026-12", count)`, chronological.
    pub per_month: Vec<(String, usize)>,
}
pub fn statistics(lib: &Library) -> Stats {
    let mut word_counts: Vec<usize> = lib
        .notes
        .iter()
        .map(|n| n.title.split_whitespace().count() + n.body.split_whitespace().count())
        .collect();
    let total_words: usize = word_counts.iter().sum();
    word_counts.sort_unstable();
    let mut folder_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut tag_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut month_counts: BTreeMap<String, usize> = BTreeMap::new();
    for n in &lib.notes {
        *folder_counts
            .entry(lib.folder_name(n.folder_id).unwrap_or("(no folder)").into())
            .or_default() += 1;
        n.tags
            .iter()
            .for_each(|t| *tag_counts.entry(t.clone()).or_default() += 1);
        if n.created_at > 0 {
            *month_counts.entry(month_of(n.created_at)).or_default() += 1;
        }
    }
    let mut per_folder: Vec<_> = folder_counts.into_iter().collect();
    per_folder.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut top_tags: Vec<_> = tag_counts.into_iter().collect();
    top_tags.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    top_tags.truncate(10);
    Stats {
        notes: lib.notes.len(),
        active: lib.notes.iter().filter(|n| !n.archived).count(),
        archived: lib.notes.iter().filter(|n| n.archived).count(),
        pinned: lib.notes.iter().filter(|n| n.pinned).count(),
        folders: lib.folders.len(),
        tags: lib.all_tags().len(),
        total_words,
        avg_words: if lib.notes.is_empty() {
            0.0
        } else {
            total_words as f64 / lib.notes.len() as f64
        },
        median_words: word_counts.get(word_counts.len() / 2).copied().unwrap_or(0),
        empty_bodies: lib
            .notes
            .iter()
            .filter(|n| n.body.trim().is_empty())
            .count(),
        longest: lib
            .notes
            .iter()
            .max_by_key(|n| n.body.split_whitespace().count())
            .map(|n| (n.id, n.title.clone(), n.body.split_whitespace().count())),
        per_folder,
        top_tags,
        per_month: month_counts.into_iter().collect(),
    }
}
/// UTC `YYYY-MM` for a Unix-millis timestamp (civil-from-days algorithm).
pub fn month_of(millis: i64) -> String {
    let days = millis.div_euclid(86_400_000) + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}")
}
/// Integrity problems that would confuse the app or a merge: duplicate
/// ids, orphan folder references, impossible timestamps, unnormalized
/// tags, and notes that are both pinned and archived.
pub fn validate(lib: &Library) -> Vec<String> {
    let mut issues = Vec::new();
    let mut seen = BTreeSet::new();
    for n in &lib.notes {
        if !seen.insert(n.id) {
            issues.push(format!("duplicate note id {}", n.id));
        }
        if n.folder_id.is_some() && lib.folder_name(n.folder_id).is_none() {
            issues.push(format!(
                "note {} references missing folder {:?}",
                n.id, n.folder_id
            ));
        }
        if n.updated_at < n.created_at {
            issues.push(format!("note {} updated before it was created", n.id));
        }
        if n.pinned && n.archived {
            issues.push(format!("note {} is pinned and archived", n.id));
        }
        for tag in &n.tags {
            if tag != &tag.trim().trim_start_matches('#').to_lowercase() || tag.is_empty() {
                issues.push(format!("note {} has unnormalized tag {tag:?}", n.id));
            }
        }
    }
    let mut folder_names = BTreeSet::new();
    for f in &lib.folders {
        if !folder_names.insert(f.name.to_lowercase()) {
            issues.push(format!("duplicate folder name {:?}", f.name));
        }
    }
    issues
}
