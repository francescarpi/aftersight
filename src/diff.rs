//! Parse unified diffs and lay them out as rows for the unified and split views.

use std::ops::Range;

use eframe::egui::text::LayoutJob;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Add,
    Del,
}

#[derive(Debug, Clone)]
pub struct Line {
    pub kind: LineKind,
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    pub text: String,
    /// Byte range of the part that changed relative to its paired line.
    pub emph: Option<Range<usize>>,
    /// Syntax-highlighted text, filled by the highlighter.
    pub job: LayoutJob,
}

#[derive(Debug, Clone)]
pub struct Hunk {
    pub old_start: u32,
    pub new_start: u32,
    /// Text after the second `@@` (usually the enclosing function).
    pub context: String,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Gap,
    /// A hunk header; it also holds the buttons that expand the fold above it.
    Hunk(usize),
    /// Unified view: (hunk, line).
    Line(usize, usize),
    /// Split view: old side and new side, each (hunk, line).
    Pair(Option<(usize, usize)>, Option<(usize, usize)>),
    /// An unchanged line outside the hunks, revealed by expanding a fold.
    Source { old: u32, new: u32 },
    /// The fold after the last hunk (its expand bar).
    Fold(usize),
}

/// Lines revealed in one fold (the unchanged lines between two hunks, or before the
/// first / after the last one): `down` from its top, `up` from its bottom.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Fold {
    pub down: u32,
    pub up: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expand {
    Up,
    Down,
    All,
}

/// Lines revealed per click on an expand button.
pub const EXPAND_STEP: u32 = 20;

/// The rows of a diff for one view, with the folds expanded as asked.
#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub rows: Vec<Row>,
    /// Lines still hidden in each fold (`hunks.len() + 1` of them).
    pub hidden: Vec<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct FileDiff {
    pub hunks: Vec<Hunk>,
    pub binary: bool,
    /// Longest line, in chars (for horizontal scrolling).
    pub max_chars: usize,
    /// The whole new side of the file, highlighted, to expand folds from. Empty when the
    /// file was added or deleted (the diff already shows all of it) or could not be read.
    pub source: Vec<Line>,
}

impl FileDiff {
    pub fn line(&self, (h, l): (usize, usize)) -> &Line {
        &self.hunks[h].lines[l]
    }

    /// The known lines of one side, with their numbers: the whole file on the new side once
    /// `source` has loaded, and otherwise what the hunks show.
    fn side(&self, old: bool) -> Vec<(u32, &str)> {
        if !old && !self.source.is_empty() {
            return (1..).zip(self.source.iter().map(|l| l.text.as_str())).collect();
        }
        let no = |l: &Line| if old { l.old_no } else { l.new_no };
        self.hunks.iter().flat_map(|h| &h.lines).filter_map(|l| Some((no(l)?, l.text.as_str()))).collect()
    }

    /// Text of lines `start..=end` of one side.
    pub fn side_text(&self, old: bool, start: u32, end: u32) -> String {
        let lines: Vec<&str> =
            self.side(old).into_iter().filter(|(n, _)| (start..=end).contains(n)).map(|(_, t)| t).collect();
        lines.join("\n")
    }

    /// Where `code` is on one side: the line it starts at, the nearest to `near`.
    pub fn find_lines(&self, old: bool, near: u32, code: &str) -> Option<u32> {
        let code: Vec<&str> = code.split('\n').collect();
        let side = self.side(old);
        side.windows(code.len())
            .filter(|w| w[w.len() - 1].0 - w[0].0 == code.len() as u32 - 1 && w.iter().map(|(_, t)| t).eq(&code))
            .map(|w| w[0].0)
            .min_by_key(|n| n.abs_diff(near))
    }

    pub fn line_count(&self) -> usize {
        self.hunks.iter().map(|h| h.lines.len()).sum()
    }
}

pub fn parse(text: &str) -> FileDiff {
    let mut diff = FileDiff::default();
    let mut old_no = 0;
    let mut new_no = 0;

    for raw in text.lines() {
        if let Some(rest) = raw.strip_prefix("@@") {
            let (old_start, new_start, context) = parse_hunk_header(rest);
            old_no = old_start;
            new_no = new_start;
            diff.hunks.push(Hunk { old_start, new_start, context, lines: Vec::new() });
            continue;
        }
        let Some(hunk) = diff.hunks.last_mut() else {
            if raw.starts_with("Binary files") || raw.starts_with("GIT binary patch") {
                diff.binary = true;
            }
            continue;
        };
        let (kind, body) = match raw.as_bytes().first() {
            Some(b'+') => (LineKind::Add, &raw[1..]),
            Some(b'-') => (LineKind::Del, &raw[1..]),
            Some(b' ') => (LineKind::Context, &raw[1..]),
            None => (LineKind::Context, ""),
            // "\ No newline at end of file" and anything else.
            _ => continue,
        };
        let (o, n) = match kind {
            LineKind::Context => (Some(old_no), Some(new_no)),
            LineKind::Add => (None, Some(new_no)),
            LineKind::Del => (Some(old_no), None),
        };
        if o.is_some() {
            old_no += 1;
        }
        if n.is_some() {
            new_no += 1;
        }
        let text = body.replace('\t', "    ");
        diff.max_chars = diff.max_chars.max(text.chars().count());
        hunk.lines.push(Line { kind, old_no: o, new_no: n, text, emph: None, job: LayoutJob::default() });
    }

    for hunk in &mut diff.hunks {
        mark_changed_words(&mut hunk.lines);
    }
    diff
}

/// Whether the file exists on both sides, so unchanged lines can be shown around hunks.
pub fn has_both_sides(diff: &FileDiff) -> bool {
    diff.hunks.first().is_some_and(|h| h.old_start > 0 && h.new_start > 0)
}

/// `rest` is what follows the leading "@@": " -a,b +c,d @@ context".
fn parse_hunk_header(rest: &str) -> (u32, u32, String) {
    let (ranges, context) = rest.split_once("@@").unwrap_or((rest, ""));
    let mut old_start = 0;
    let mut new_start = 0;
    for part in ranges.split_whitespace() {
        let num = |s: &str| s.split(',').next().and_then(|n| n.parse().ok()).unwrap_or(0);
        if let Some(r) = part.strip_prefix('-') {
            old_start = num(r);
        } else if let Some(r) = part.strip_prefix('+') {
            new_start = num(r);
        }
    }
    (old_start, new_start, context.trim().to_string())
}

/// Runs of consecutive deletions followed by additions, as index ranges.
fn change_blocks(lines: &[Line]) -> Vec<(Range<usize>, Range<usize>)> {
    let mut blocks = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].kind != LineKind::Del {
            i += 1;
            continue;
        }
        let del_start = i;
        while i < lines.len() && lines[i].kind == LineKind::Del {
            i += 1;
        }
        let add_start = i;
        while i < lines.len() && lines[i].kind == LineKind::Add {
            i += 1;
        }
        blocks.push((del_start..add_start, add_start..i));
    }
    blocks
}

/// For each deleted line paired with an added one, highlight the part in the middle
/// that differs (after stripping the common prefix and suffix).
fn mark_changed_words(lines: &mut [Line]) {
    for (dels, adds) in change_blocks(lines) {
        for (d, a) in dels.zip(adds) {
            if let Some((rd, ra)) = changed_ranges(&lines[d].text, &lines[a].text) {
                lines[d].emph = Some(rd);
                lines[a].emph = Some(ra);
            }
        }
    }
}

fn changed_ranges(old: &str, new: &str) -> Option<(Range<usize>, Range<usize>)> {
    let o: Vec<(usize, char)> = old.char_indices().collect();
    let n: Vec<(usize, char)> = new.char_indices().collect();
    let prefix = o.iter().zip(&n).take_while(|(a, b)| a.1 == b.1).count();
    let max_suffix = o.len().min(n.len()) - prefix;
    let suffix = o
        .iter()
        .rev()
        .zip(n.iter().rev())
        .take(max_suffix)
        .take_while(|(a, b)| a.1 == b.1)
        .count();

    // Only worth it if the lines share real content, not just indentation.
    let indent = o.iter().take_while(|(_, c)| c.is_whitespace()).count().min(prefix);
    if prefix + suffix - indent < 3 {
        return None;
    }
    let byte = |v: &[(usize, char)], s: &str, i: usize| v.get(i).map_or(s.len(), |(b, _)| *b);
    let ro = byte(&o, old, prefix)..byte(&o, old, o.len() - suffix);
    let rn = byte(&n, new, prefix)..byte(&n, new, n.len() - suffix);
    Some((ro, rn))
}

/// A fold in new-side line numbers: `start..=end` (empty when `end < start`), and the
/// offset from new to old line numbers inside it.
#[derive(Debug, Clone, Copy)]
struct FoldRange {
    start: u32,
    end: u32,
    delta: i64,
}

impl FoldRange {
    fn size(&self) -> u32 {
        (self.end + 1).saturating_sub(self.start)
    }

    fn row(&self, new: u32) -> Row {
        Row::Source { old: (new as i64 + self.delta) as u32, new }
    }
}

/// (old, new) line numbers of the last line before the hunk and the first one after it.
fn hunk_edges(h: &Hunk) -> ((i64, i64), (i64, i64)) {
    let first = |f: fn(&Line) -> Option<u32>| h.lines.iter().find_map(f);
    let last = |f: fn(&Line) -> Option<u32>| h.lines.iter().rev().find_map(f);
    let (os, ns) = (h.old_start as i64, h.new_start as i64);
    // A side with no lines in the hunk sits right after its `start` line.
    let before = (first(|l| l.old_no).map_or(os, |n| n as i64 - 1), first(|l| l.new_no).map_or(ns, |n| n as i64 - 1));
    let after = (last(|l| l.old_no).map_or(os + 1, |n| n as i64 + 1), last(|l| l.new_no).map_or(ns + 1, |n| n as i64 + 1));
    (before, after)
}

/// The folds of a diff (`hunks.len() + 1`), or `None` for each when there is no source to
/// fill them from (or it does not match the diff).
fn fold_ranges(diff: &FileDiff) -> Vec<Option<FoldRange>> {
    let n = diff.hunks.len();
    let len = diff.source.len() as i64;
    (0..=n)
        .map(|g| {
            if len == 0 || n == 0 {
                return None;
            }
            let start = if g == 0 { 1 } else { hunk_edges(&diff.hunks[g - 1]).1.1 };
            let (end, delta) = if g == n {
                let (old, new) = hunk_edges(&diff.hunks[n - 1]).1;
                (len, old - new)
            } else {
                let (old, new) = hunk_edges(&diff.hunks[g]).0;
                (new, old - new)
            };
            (start >= 1 && end <= len && end >= start - 1)
                .then(|| FoldRange { start: start as u32, end: end as u32, delta })
        })
        .collect()
}

/// Rows for the unified (`split == false`) or side-by-side view, with each fold expanded
/// as `folds` says (missing entries count as closed).
pub fn layout(diff: &FileDiff, folds: &[Fold], split: bool) -> Layout {
    let ranges = fold_ranges(diff);
    let mut rows = vec![Row::Gap];
    let mut hidden = Vec::new();

    // Lines of fold `g` shown from its top and from its bottom, and whether it is fully
    // open (the hunks around it then join up).
    let open = |g: usize| -> (u32, u32, u32, bool) {
        let Some(r) = ranges[g] else { return (0, 0, 0, false) };
        let f = folds.get(g).copied().unwrap_or_default();
        let size = r.size();
        let down = f.down.min(size);
        let up = f.up.min(size - down);
        let left = size - down - up;
        (down, up, left, size > 0 && left == 0)
    };

    for (h, hunk) in diff.hunks.iter().enumerate() {
        let (down, up, left, merged) = open(h);
        hidden.push(left);
        if let Some(r) = ranges[h] {
            if merged {
                rows.extend((r.start..=r.end).map(|n| r.row(n)));
            } else {
                rows.extend((r.start..r.start + down).map(|n| r.row(n)));
            }
        }
        if !merged {
            if h > 0 {
                rows.push(Row::Gap);
            }
            rows.push(Row::Hunk(h));
            if let Some(r) = ranges[h] {
                rows.extend((r.end + 1 - up..=r.end).map(|n| r.row(n)));
            }
        }

        if !split {
            rows.extend((0..hunk.lines.len()).map(|l| Row::Line(h, l)));
            continue;
        }
        let mut i = 0;
        let lines = &hunk.lines;
        while i < lines.len() {
            if lines[i].kind == LineKind::Context {
                rows.push(Row::Pair(Some((h, i)), Some((h, i))));
                i += 1;
                continue;
            }
            let del_start = i;
            while i < lines.len() && lines[i].kind == LineKind::Del {
                i += 1;
            }
            let add_start = i;
            while i < lines.len() && lines[i].kind == LineKind::Add {
                i += 1;
            }
            let (dels, adds) = (add_start - del_start, i - add_start);
            for k in 0..dels.max(adds) {
                rows.push(Row::Pair(
                    (k < dels).then_some((h, del_start + k)),
                    (k < adds).then_some((h, add_start + k)),
                ));
            }
        }
    }

    // The fold after the last hunk only opens downwards.
    let last = diff.hunks.len();
    let (down, _, left, _) = open(last);
    hidden.push(left);
    if let Some(r) = ranges[last] {
        rows.extend((r.start..r.start + down).map(|n| r.row(n)));
        if left > 0 {
            rows.push(Row::Fold(last));
        }
    }
    rows.push(Row::Gap);
    Layout { rows, hidden }
}

/// The fold to open for more unchanged lines above or below the hunk that `row` belongs to.
/// Hunks that joined count as one, so it is the nearest fold that still hides something.
pub fn fold_near(layout: &Layout, row: usize, below: bool) -> Option<usize> {
    let hunks = layout.hidden.len().checked_sub(1)?;
    let hunk = (layout.rows.iter().take(row + 1).rev())
        .find_map(|r| match *r {
            Row::Hunk(h) | Row::Line(h, _) | Row::Pair(Some((h, _)), _) | Row::Pair(None, Some((h, _))) => Some(h),
            _ => None,
        })
        .unwrap_or(0);
    let hides = |g: &usize| layout.hidden[*g] > 0;
    if below { (hunk + 1..=hunks).find(hides) } else { (0..=hunk.min(hunks)).rev().find(hides) }
}

/// Apply one click on an expand button of fold `g` to `fold`.
pub fn expand(fold: &mut Fold, hidden: u32, how: Expand) {
    match how {
        Expand::Down => fold.down += hidden.min(EXPAND_STEP),
        Expand::Up => fold.up += hidden.min(EXPAND_STEP),
        Expand::All => fold.down += hidden,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "diff --git a/f.rs b/f.rs
--- a/f.rs
+++ b/f.rs
@@ -10,4 +10,5 @@ struct App {
     repo: Option<PathBuf>,
-    diff: String,
+    diff: Vec<DiffLine>,
+    filter: String,
     error: Option<String>,
\\ No newline at end of file
";

    #[test]
    fn parses_hunks_and_numbers() {
        let d = parse(SAMPLE);
        assert_eq!(d.hunks.len(), 1);
        let h = &d.hunks[0];
        assert_eq!((h.old_start, h.new_start), (10, 10));
        assert_eq!(h.context, "struct App {");
        assert_eq!(h.lines.len(), 5);
        assert_eq!((h.lines[1].old_no, h.lines[1].new_no), (Some(11), None));
        assert_eq!((h.lines[2].old_no, h.lines[2].new_no), (None, Some(11)));
        assert_eq!((h.lines[4].old_no, h.lines[4].new_no), (Some(12), Some(13)));
    }

    #[test]
    fn marks_changed_words() {
        let d = parse(SAMPLE);
        let l = &d.hunks[0].lines;
        assert_eq!(&l[1].text[l[1].emph.clone().unwrap()], "String");
        assert_eq!(&l[2].text[l[2].emph.clone().unwrap()], "Vec<DiffLine>");
        assert!(l[3].emph.is_none());
    }

    #[test]
    fn split_rows_pair_changes() {
        let d = parse(SAMPLE);
        let rows = layout(&d, &[], true).rows;
        // Gap, Hunk, ctx, (del|add), (-|add), ctx, Gap
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[3], Row::Pair(Some((0, 1)), Some((0, 2))));
        assert_eq!(rows[4], Row::Pair(None, Some((0, 3))));
    }

    /// Two hunks in a 60-line file, with `source` filled like the worker does.
    fn two_hunks() -> FileDiff {
        let text = "@@ -10,3 +10,3 @@
 a
-b
+B
 c
@@ -40,2 +40,3 @@
 x
+y
 z
";
        let mut d = parse(text);
        d.source = (1..=61)
            .map(|n| Line {
                kind: LineKind::Context,
                old_no: None,
                new_no: Some(n),
                text: format!("line {n}"),
                emph: None,
                job: LayoutJob::default(),
            })
            .collect();
        d
    }

    #[test]
    fn folds_closed() {
        let d = two_hunks();
        let l = layout(&d, &[], false);
        // Before hunk 0: lines 1..=9. Between: 13..=39. After: 43..=61.
        assert_eq!(l.hidden, vec![9, 27, 19]);
        assert_eq!(l.rows[0], Row::Gap);
        assert_eq!(l.rows[1], Row::Hunk(0));
        assert_eq!(l.rows.iter().filter(|r| matches!(r, Row::Source { .. })).count(), 0);
        assert_eq!(l.rows[l.rows.len() - 2], Row::Fold(2));
    }

    #[test]
    fn folds_expand_and_merge() {
        let d = two_hunks();
        let mut folds = vec![Fold::default(); 3];
        expand(&mut folds[1], 27, Expand::Down);
        expand(&mut folds[1], 7, Expand::Up);
        expand(&mut folds[2], 19, Expand::Down);
        let l = layout(&d, &folds, false);
        assert_eq!(l.hidden, vec![9, 0, 0]);
        let sources: Vec<(u32, u32)> =
            l.rows.iter().filter_map(|r| if let Row::Source { old, new } = r { Some((*old, *new)) } else { None }).collect();
        // Fold 1 fully open (13..=39), the second hunk has no header any more.
        assert_eq!(sources.first(), Some(&(13, 13)));
        assert_eq!(sources[26], (39, 39));
        assert!(!l.rows.contains(&Row::Hunk(1)));
        // After the last hunk: new 43 is old 42 (the hunk added one line).
        assert_eq!(sources[27], (42, 43));
        assert_eq!(sources.last(), Some(&(60, 61)));
        assert!(!l.rows.iter().any(|r| matches!(r, Row::Fold(_))));
    }

    #[test]
    fn binary() {
        let d = parse("diff --git a/x b/x\nBinary files a/x and b/x differ\n");
        assert!(d.binary);
        assert!(d.hunks.is_empty());
    }

    #[test]
    fn finds_lines_by_their_text() {
        let d = parse(SAMPLE);
        assert_eq!(d.side_text(true, 11, 12), "    diff: String,\n    error: Option<String>,");
        assert_eq!(d.side_text(false, 11, 12), "    diff: Vec<DiffLine>,\n    filter: String,");
        // Written when it was on line 40.
        assert_eq!(d.find_lines(false, 40, "    filter: String,\n    error: Option<String>,"), Some(12));
        assert_eq!(d.find_lines(true, 11, "    filter: String,"), None);

        let d = parse("@@ -0,0 +1,5 @@\n+a\n+}\n+b\n+c\n+}\n");
        assert_eq!(d.find_lines(false, 2, "}"), Some(2));
        assert_eq!(d.find_lines(false, 4, "}"), Some(5));
    }
}
