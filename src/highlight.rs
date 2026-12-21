//! Syntax highlighting of diff lines with syntect.

use std::ops::Range;
use std::sync::OnceLock;

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{Color32, FontId};
use syntect::easy::HighlightLines;
use std::str::FromStr;

use syntect::highlighting::{Color, ScopeSelectors, Style, StyleModifier, Theme, ThemeItem, ThemeSettings};
use syntect::parsing::{SyntaxDefinition, SyntaxReference, SyntaxSet};

use crate::diff::{FileDiff, Line, LineKind};
use crate::theme;

/// Above this many lines we skip syntax highlighting to stay responsive.
const MAX_HIGHLIGHT_LINES: usize = 5_000;

/// Syntaxes bat's set does not have, built on the ones it has, with their file
/// extensions (lowercase).
const OWN_SYNTAXES: &[(&[&str], &str)] =
    &[(&["astro"], include_str!("../assets/syntaxes/Astro.sublime-syntax"))];

pub struct Highlighter {
    syntaxes: SyntaxSet,
    /// bat's set plus `OWN_SYNTAXES`, built the first time one of them is needed:
    /// rebuilding the whole set takes about 250 ms.
    extended: OnceLock<SyntaxSet>,
}

impl Highlighter {
    pub fn new() -> Self {
        // bat's syntax set: syntect's defaults plus TypeScript/TSX, TOML, Dockerfile,
        // Kotlin, Swift, Zig, Vue, Svelte, Terraform, Nix… (~200 languages).
        Self { syntaxes: two_face::syntax::extra_newlines(), extended: OnceLock::new() }
    }

    /// The set that holds `path`'s syntax: the extended one for our own syntaxes.
    fn set_for(&self, path: &str) -> &SyntaxSet {
        let name = path.rsplit('/').next().unwrap_or(path);
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        let own = ext.is_some_and(|e| OWN_SYNTAXES.iter().any(|(exts, _)| exts.contains(&e.as_str())));
        if !own {
            return &self.syntaxes;
        }
        self.extended.get_or_init(|| {
            let mut builder = self.syntaxes.clone().into_builder();
            for (_, source) in OWN_SYNTAXES {
                let syntax = SyntaxDefinition::load_from_str(source, true, None)
                    .expect("built-in syntax definition");
                builder.add(syntax);
            }
            builder.build()
        })
    }

    /// Syntax for `path`, and the set it belongs to: by extension (any case), then by
    /// file name (`Dockerfile`, `Makefile`…), then by the first line of the file
    /// (shebang, `<?xml`…).
    fn syntax_for(&self, path: &str, first_line: Option<&str>) -> (&SyntaxSet, &SyntaxReference) {
        let set = self.set_for(path);
        let name = path.rsplit('/').next().unwrap_or(path);
        let ext = name.rsplit_once('.').map(|(_, e)| e);
        let by_token = |t: &str| {
            set.find_syntax_by_extension(t)
                .or_else(|| set.find_syntax_by_extension(&t.to_ascii_lowercase()))
        };
        let syntax = ext
            .and_then(by_token)
            .or_else(|| by_token(name))
            .or_else(|| first_line.and_then(|l| set.find_syntax_by_first_line(l)))
            .unwrap_or_else(|| set.find_syntax_plain_text());
        (set, syntax)
    }

    /// Human-readable language name for the status bar.
    pub fn language(&self, path: &str, diff: &FileDiff) -> String {
        self.syntax_for(path, first_line(diff)).1.name.clone()
    }

    /// Every line of a whole file, highlighted, as context lines numbered from 1.
    pub fn highlight_source(&self, text: &str, path: &str) -> Vec<Line> {
        let font = theme::code(12.5);
        let raw: Vec<&str> = text.lines().collect();
        let plain = raw.len() > MAX_HIGHLIGHT_LINES;
        let (set, syntax) = self.syntax_for(path, raw.first().copied());
        let code_theme = code_theme();
        let mut state = HighlightLines::new(syntax, &code_theme);
        raw.iter()
            .enumerate()
            .map(|(i, raw)| {
                let text = raw.replace('\t', "    ");
                let with_newline = format!("{text}\n");
                let ranges =
                    if plain { Vec::new() } else { state.highlight_line(&with_newline, set).unwrap_or_default() };
                let job = build_job(&text, &ranges, None, Color32::TRANSPARENT, &font);
                Line { kind: LineKind::Context, old_no: None, new_no: Some(i as u32 + 1), text, emph: None, job }
            })
            .collect()
    }

    /// Fill `line.job` for every line in the diff.
    pub fn highlight(&self, diff: &mut FileDiff, path: &str) {
        let font = theme::code(12.5);
        let plain = diff.line_count() > MAX_HIGHLIGHT_LINES;
        let (set, syntax) = self.syntax_for(path, first_line(diff));
        // Built from the current palette on every call (cheap), so a theme change
        // only needs the diffs to be highlighted again.
        let code_theme = code_theme();

        for hunk in &mut diff.hunks {
            // Highlight the old and new sides separately so multi-line constructs
            // (strings, comments) keep their state on each side.
            let mut old_side = HighlightLines::new(syntax, &code_theme);
            let mut new_side = HighlightLines::new(syntax, &code_theme);
            for line in &mut hunk.lines {
                let text = format!("{}\n", line.text);
                let ranges = if plain {
                    Vec::new()
                } else {
                    let old = matches!(line.kind, LineKind::Context | LineKind::Del)
                        .then(|| old_side.highlight_line(&text, set).ok())
                        .flatten();
                    let new = matches!(line.kind, LineKind::Context | LineKind::Add)
                        .then(|| new_side.highlight_line(&text, set).ok())
                        .flatten();
                    new.or(old).unwrap_or_default()
                };
                let emph_bg = match line.kind {
                    LineKind::Add => theme::pal().add_emph,
                    LineKind::Del => theme::pal().del_emph,
                    LineKind::Context => Color32::TRANSPARENT,
                };
                line.job = build_job(&line.text, &ranges, line.emph.clone(), emph_bg, &font);
            }
        }
    }
}

/// First line of the file if the diff shows it (the first hunk starts at line 1).
fn first_line(diff: &FileDiff) -> Option<&str> {
    let hunk = diff.hunks.first()?;
    let line = hunk.lines.iter().find(|l| matches!(l.kind, LineKind::Context | LineKind::Add))?;
    (line.new_no == Some(1)).then_some(line.text.as_str())
}

fn to_color32(style: &Style) -> Color32 {
    let c = style.foreground;
    Color32::from_rgb(c.r, c.g, c.b)
}

/// Turn syntect spans into a LayoutJob, adding a background over the `emph` byte range.
fn build_job(
    text: &str,
    spans: &[(Style, &str)],
    emph: Option<Range<usize>>,
    emph_bg: Color32,
    font: &FontId,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    let emph = emph.unwrap_or(0..0);
    let format = |color: Color32, emphasized: bool| TextFormat {
        font_id: font.clone(),
        color,
        background: if emphasized { emph_bg } else { Color32::TRANSPARENT },
        ..Default::default()
    };

    // Without highlighting, treat the whole line as one span.
    let spans: Vec<(Color32, &str)> = if spans.is_empty() {
        vec![(theme::pal().text, text)]
    } else {
        spans.iter().map(|(s, t)| (to_color32(s), *t)).collect()
    };

    let mut pos = 0;
    for (color, piece) in spans {
        let piece = piece.strip_suffix('\n').unwrap_or(piece);
        let start = pos;
        let end = (pos + piece.len()).min(text.len());
        // Split the span at the emphasis boundaries.
        let mut cuts = vec![start, end];
        for b in [emph.start, emph.end] {
            if b > start && b < end {
                cuts.push(b);
            }
        }
        cuts.sort_unstable();
        for w in cuts.windows(2) {
            if w[0] < w[1] {
                let inside = w[0] >= emph.start && w[1] <= emph.end && emph.start < emph.end;
                job.append(&text[w[0]..w[1]], 0.0, format(color, inside));
            }
        }
        pos = end;
    }
    job
}

/// The current palette's syntax colors as a syntect theme.
fn code_theme() -> Theme {
    let p = theme::pal();
    let c = &p.syntax;
    let rules: [(&str, Color32); 15] = [
        ("comment, punctuation.definition.comment", c.comment),
        ("string, punctuation.definition.string", c.string),
        ("constant.numeric, constant.character", c.number),
        ("constant.language, variable.language", c.keyword),
        ("keyword, storage, keyword.operator.word", c.keyword),
        ("keyword.operator, punctuation.accessor", c.operator),
        ("entity.name.type, entity.name.struct, entity.name.enum, entity.name.class, entity.name.trait, support.type, support.class, entity.other.inherited-class", c.type_),
        ("entity.name.function, support.function, variable.function, meta.function-call.identifier", c.function),
        ("entity.name.macro, support.macro, meta.macro", c.macro_),
        ("meta.annotation, meta.attribute, punctuation.definition.annotation", c.attribute),
        ("entity.name.tag", c.tag),
        ("entity.other.attribute-name, support.type.property-name", c.function),
        ("markup.heading, entity.name.section", c.type_),
        ("markup.inserted", p.add),
        ("markup.deleted", p.del),
    ];
    let color = |c: Color32| Color { r: c.r(), g: c.g(), b: c.b(), a: 0xff };
    Theme {
        name: Some(p.id.into()),
        author: None,
        settings: ThemeSettings { foreground: Some(color(p.text)), ..Default::default() },
        scopes: rules
            .iter()
            .map(|(scope, c)| ThemeItem {
                scope: ScopeSelectors::from_str(scope).expect("valid scope selector"),
                style: StyleModifier { foreground: Some(color(*c)), background: None, font_style: None },
            })
            .collect(),
    }
}

#[cfg(test)]
mod bench {
    #[test]
    #[ignore]
    fn time_load() {
        use std::time::Instant;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let t = Instant::now();
        let h = super::Highlighter::new();
        eprintln!("highlighter init: {:?}", t.elapsed());
        let t = Instant::now();
        let snap = crate::git::snapshot(root).unwrap();
        eprintln!("snapshot: {:?}", t.elapsed());
        for path in ["src/ui/diff_view.rs", "src/app.rs", "src/git.rs"] {
            let raw = std::process::Command::new("git").args(["-C", root.to_str().unwrap(), "diff", "085876b", "--", path]).output().unwrap();
            let raw = String::from_utf8_lossy(&raw.stdout);
            let t = Instant::now();
            let mut d = crate::diff::parse(&raw);
            let tp = t.elapsed();
            let t = Instant::now();
            h.highlight(&mut d, path);
            eprintln!("{path}: {} lines, parse {:?}, highlight {:?}", d.line_count(), tp, t.elapsed());
            let text = std::fs::read_to_string(root.join(path)).unwrap();
            let t = Instant::now();
            let source = h.highlight_source(&text, path);
            eprintln!("{path}: whole file, {} lines, highlight {:?}", source.len(), t.elapsed());
        }
        let _ = snap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_languages() {
        let h = Highlighter::new();
        let lang = |path: &str, first: Option<&str>| h.syntax_for(path, first).1.name.clone();
        for (path, want) in [
            ("src/app.ts", "TypeScript"),
            ("src/App.tsx", "TypeScriptReact"),
            ("Cargo.toml", "TOML"),
            ("Dockerfile", "Dockerfile"),
            ("Makefile", "Makefile"),
            ("main.rs", "Rust"),
            ("view.vue", "Vue Component"),
            ("App.swift", "Swift"),
            ("Main.kt", "Kotlin"),
            ("build.zig", "Zig"),
            ("main.tf", "Terraform"),
            ("style.SCSS", "SCSS"),
            ("src/pages/index.astro", "Astro"),
        ] {
            assert_eq!(lang(path, None), want, "{path}");
        }
        assert_eq!(lang("bin/deploy", Some("#!/usr/bin/env bash")), "Bourne Again Shell (bash)");
        assert_eq!(lang("bin/tool", Some("#!/usr/bin/env python3")), "Python");
    }

    /// The frontmatter is TypeScript and the template is HTML with expressions.
    #[test]
    fn highlights_astro() {
        let h = Highlighter::new();
        let (set, syntax) = h.syntax_for("src/pages/index.astro", None);
        let scopes = |text: &str| -> Vec<String> {
            let mut state = syntect::parsing::ParseState::new(syntax);
            let mut stack = syntect::parsing::ScopeStack::new();
            let mut out = Vec::new();
            for line in text.split_inclusive('\n') {
                for (_, op) in state.parse_line(line, set).unwrap() {
                    stack.apply(&op).unwrap();
                    out.push(format!("{stack:?}"));
                }
            }
            out
        };
        let all = scopes(concat!(
            "---\nconst items: string[] = [];\n---\n",
            "<ul>{items.map((i) => <li>{i}</li>)}</ul>\n",
            "<style>\n  ul { color: red; }\n</style>\n",
        ));
        let has = |part: &str| all.iter().any(|s| s.contains(part));
        assert!(has("source.ts.embedded.astro") && has("storage.type.ts"), "{all:#?}");
        assert!(has("entity.name.tag.tsx"), "JSX inside an expression: {all:#?}");
        assert!(has("support.type.property-name.css"), "the expression must end: {all:#?}");
        assert!(!all.last().unwrap().contains("source.tsx"), "{all:#?}");
    }
}
