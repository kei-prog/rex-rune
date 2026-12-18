//! Keyboard link & code hints: label every visible URL, file path, and (in copy/code mode)
//! code block / inline code / standalone shell command in a rendered [`Frame`].
pub mod code;
pub mod file_paths;
pub mod snapshot;

use crate::links::{Link, Target as LinkTarget};
use crate::terminal::Frame;
use code::{CodeHintCandidate, extract_code_hint_candidates};
use file_paths::{ResolvedTarget, classify_uri, detect_all_links_in_lines};
use snapshot::{
    RowCellSpan, ViewportSnapshot, build_line_snapshot_at, build_viewport_snapshot_with_body_bg,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Keys used for hint labels, home row first.
pub const HINT_ALPHABET: &[u8] = b"asdfghjklqwertyuiopzxcvbnm";

/// Which visible terminal items `pane.hints` should label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintScope {
    /// Only URLs and file paths (default for opening links).
    Links,
    /// Only code blocks, inline code spans, and standalone shell commands (always copies).
    Code,
    /// Both links and code/command snippets (default for copy hints).
    All,
}

/// Target resolved for a single labeled hint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HintTarget {
    Url(String),
    LocalFile {
        resolved_path: PathBuf,
        display_path: String,
        line: Option<u32>,
        column: Option<u32>,
    },
    RemoteFile {
        remote_path: String,
        line: Option<u32>,
        column: Option<u32>,
    },
    CopyText(String),
}

impl HintTarget {
    /// Text placed on the clipboard when this hint is activated in copy mode.
    #[must_use]
    pub fn copyable_string(&self) -> String {
        match self {
            Self::Url(url) => url.clone(),
            Self::LocalFile { display_path, .. } => display_path.clone(),
            Self::RemoteFile { remote_path, .. } => remote_path.clone(),
            Self::CopyText(text) => text.clone(),
        }
    }
}

/// A labeled hint positioned on one or more cell spans in the viewport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkHint {
    pub label: String,
    pub target: HintTarget,
    pub spans: Vec<RowCellSpan>,
}

/// Returns `count` distinct labels of equal length (so no label is a prefix of another).
#[must_use]
pub fn hint_labels(count: usize) -> Vec<String> {
    if count == 0 {
        return Vec::new();
    }
    let n = HINT_ALPHABET.len();
    let mut len = 1;
    let mut capacity = n;
    while capacity < count {
        len += 1;
        capacity *= n;
    }
    (0..count)
        .map(|mut i| {
            let mut label = vec![0u8; len];
            for slot in label.iter_mut().rev() {
                *slot = HINT_ALPHABET[i % n];
                i /= n;
            }
            String::from_utf8(label).unwrap_or_default()
        })
        .collect()
}

/// Compact single-line preview for copy confirmation notices.
#[must_use]
pub fn format_copy_toast_preview(text: &str) -> String {
    let mut lines = text.lines();
    let Some(first) = lines.next() else {
        return String::new();
    };
    let rest_count = lines.count();
    let trimmed = first.trim();
    if rest_count == 0 {
        trimmed.to_owned()
    } else {
        format!("{trimmed} (+{rest_count} lines)")
    }
}

/// Heuristic filter for remote file paths so natural prose like `iPhone/Mac` is not treated as a
/// remote file link when local filesystem existence checks cannot be performed.
#[must_use]
pub fn looks_like_remote_file_path(path: &str) -> bool {
    if path.starts_with('/')
        || path.starts_with("~/")
        || path.starts_with("./")
        || path.starts_with("../")
    {
        return true;
    }
    let last = path.rsplit('/').next().unwrap_or(path);
    if let Some((stem, ext)) = last.rsplit_once('.') {
        !stem.is_empty()
            && (1..=10).contains(&ext.len())
            && ext.bytes().all(|b| b.is_ascii_alphanumeric())
    } else {
        false
    }
}

/// Resolves a candidate local file path against `home` (for `~/…`) and `cwd` (for relative paths).
#[must_use]
pub fn resolve_local_file_path(
    raw: &str,
    cwd: Option<&Path>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed == "~" {
        return home.map(Path::to_path_buf);
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return home.map(|h| h.join(rest));
    }
    let candidate = Path::new(trimmed);
    if candidate.is_absolute() {
        Some(candidate.to_path_buf())
    } else {
        cwd.map(|dir| dir.join(candidate))
    }
}

/// Detects an openable URL or local/remote file path covering cell `index` (`row * cols + col`).
/// Uses the same URL/path rules as [`collect_hints`] so Ctrl+click and keyboard link hints agree,
/// while scanning only the single logical line under `index` so Ctrl+hover stays O(1 line).
#[must_use]
pub fn detect_target_at(
    frame: &Frame,
    index: usize,
    is_local: bool,
    cwd: Option<&Path>,
    home: Option<&Path>,
    rendered_body_bg: Option<u32>,
) -> Option<(Link, HintTarget)> {
    let cols = usize::from(frame.cols);
    if cols == 0 {
        return None;
    }
    let row_idx = index / cols;
    let col_idx = index % cols;
    let raw_cell = frame.cells.get(row_idx)?.get(col_idx)?;
    let cell = if raw_cell.spacer_tail && col_idx > 0 {
        &frame.cells[row_idx][col_idx - 1]
    } else {
        raw_cell
    };
    if let Some(link) = frame.link_at(index) {
        let target = HintTarget::Url(link.target.as_str().to_owned());
        return Some((link, target));
    }
    let row = row_idx as u32;
    let col = col_idx as u16;
    let mut exists_cache = HashMap::new();

    // If the cell carries an explicit OSC 8 hyperlink that `frame.link_at` did not open (e.g.
    // `file://...` or a disallowed scheme), resolve only that URI instead of falling through to
    // misleading display text.
    if let Some(raw_uri) = cell.link.as_deref() {
        let trimmed = raw_uri.trim();
        let classified = classify_uri(trimmed);
        let target = resolve_target(&classified, is_local, cwd, home, true, &mut exists_cache)
            .or_else(|| crate::links::openable(trimmed).map(HintTarget::Url))?;
        let cells = &frame.cells[row_idx];
        let mut start_col = col_idx;
        while start_col > 0 && cells[start_col - 1].link.as_deref() == Some(raw_uri) {
            start_col -= 1;
        }
        let mut end_col = col_idx;
        while end_col + 1 < cells.len() && cells[end_col + 1].link.as_deref() == Some(raw_uri) {
            end_col += 1;
        }
        return Some((
            Link {
                target: link_target(&target),
                start: row_idx * cols + start_col,
                end: row_idx * cols + end_col,
            },
            target,
        ));
    }

    // Blank rows cannot contain a plain-text URL or file path; skip snapshot work.
    if frame.cells[row_idx]
        .iter()
        .all(|c| c.text.trim().is_empty())
    {
        return None;
    }

    let (line, concealed_spans) = build_line_snapshot_at(frame, row_idx, rendered_body_bg)?;
    let cwd_for_bare = is_local.then_some(cwd).flatten();
    let single = [line.text()];
    for detected in detect_all_links_in_lines(&single, cwd_for_bare)
        .into_iter()
        .flatten()
    {
        let spans = line.cell_spans_for_char_range(detected.char_span);
        let hits = spans
            .iter()
            .any(|s| s.row == row && col >= s.start_col && col < s.end_col);
        if !hits {
            continue;
        }
        let overlaps_concealed = spans.iter().any(|s| {
            concealed_spans
                .iter()
                .any(|c| c.row == s.row && s.start_col < c.end_col && c.start_col < s.end_col)
        });
        if overlaps_concealed {
            continue;
        }
        let Some(target) = resolve_target(
            &detected.target,
            is_local,
            cwd,
            home,
            false,
            &mut exists_cache,
        ) else {
            continue;
        };
        let first = spans.first()?;
        let last = spans.last()?;
        let start = first.row as usize * cols + usize::from(first.start_col);
        let end_col = last.end_col.saturating_sub(1);
        let end = last.row as usize * cols + usize::from(end_col);
        return Some((
            Link {
                target: link_target(&target),
                start,
                end,
            },
            target,
        ));
    }
    None
}

fn link_target(target: &HintTarget) -> LinkTarget {
    match target {
        HintTarget::Url(url) => LinkTarget::Url(url.clone()),
        _ => LinkTarget::LocalPath(link_display_uri(target)),
    }
}

fn link_display_uri(target: &HintTarget) -> String {
    match target {
        HintTarget::Url(url) => url.clone(),
        HintTarget::LocalFile {
            display_path,
            line: Some(line),
            column: Some(col),
            ..
        } => format!("{display_path}:{line}:{col}"),
        HintTarget::LocalFile {
            display_path,
            line: Some(line),
            column: None,
            ..
        } => format!("{display_path}:{line}"),
        HintTarget::LocalFile { display_path, .. } => display_path.clone(),
        HintTarget::RemoteFile {
            remote_path,
            line: Some(line),
            column: Some(col),
        } => format!("{remote_path}:{line}:{col}"),
        HintTarget::RemoteFile {
            remote_path,
            line: Some(line),
            column: None,
        } => format!("{remote_path}:{line}"),
        HintTarget::RemoteFile { remote_path, .. } => remote_path.clone(),
        HintTarget::CopyText(text) => text.clone(),
    }
}

/// Collects labeled hints from a rendered [`Frame`] in top-to-bottom, left-to-right reading order.
#[must_use]
pub fn collect_hints(
    frame: &Frame,
    scope: HintScope,
    is_local: bool,
    cwd: Option<&Path>,
    home: Option<&Path>,
) -> Vec<LinkHint> {
    collect_hints_in_viewport(
        frame,
        scope,
        is_local,
        cwd,
        home,
        0..u32::from(frame.rows),
        frame.cols,
        None,
    )
}

/// Collects labeled hints restricted to the visible cell window (`visible_rows` and
/// `0..visible_cols`) before assigning labels, so cropped panes never label or activate hidden rows.
/// `rendered_body_bg` is the effective pane background colour drawn in place of `frame.bg`.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn collect_hints_in_viewport(
    frame: &Frame,
    scope: HintScope,
    is_local: bool,
    cwd: Option<&Path>,
    home: Option<&Path>,
    visible_rows: std::ops::Range<u32>,
    visible_cols: u16,
    rendered_body_bg: Option<u32>,
) -> Vec<LinkHint> {
    let include_bg = matches!(scope, HintScope::Code | HintScope::All);
    let snap = build_viewport_snapshot_with_body_bg(frame, include_bg, rendered_body_bg);

    let link_items = if matches!(scope, HintScope::Links | HintScope::All) {
        collect_links_from_snapshot(&snap, is_local, cwd, home)
    } else {
        Vec::new()
    };

    let code_items = match snap.bg.as_ref() {
        Some(bg) if include_bg => extract_code_hint_candidates(&snap.soft_wrapped_lines, bg),
        _ => Vec::new(),
    };

    let merged: Vec<_> = merge_link_and_code_hints(link_items, code_items)
        .into_iter()
        .filter(|(_, spans)| {
            !spans.is_empty()
                && spans
                    .iter()
                    .all(|s| visible_rows.contains(&s.row) && s.start_col < visible_cols)
        })
        .collect();
    hint_labels(merged.len())
        .into_iter()
        .zip(merged)
        .map(|(label, (target, spans))| LinkHint {
            label,
            target,
            spans,
        })
        .collect()
}

fn resolve_target(
    classified: &ResolvedTarget,
    is_local: bool,
    cwd: Option<&Path>,
    home: Option<&Path>,
    is_osc8: bool,
    exists_cache: &mut HashMap<PathBuf, bool>,
) -> Option<HintTarget> {
    match classified {
        ResolvedTarget::ExternalUrl { url } => crate::links::openable(url).map(HintTarget::Url),
        ResolvedTarget::ThreadLink { .. } => None,
        _ => {
            let raw_path = classified.path()?;
            let line = classified.line();
            let column = classified.col();
            if is_local {
                let resolved = resolve_local_file_path(raw_path, cwd, home)?;
                let exists = *exists_cache
                    .entry(resolved.clone())
                    .or_insert_with(|| resolved.exists());
                exists.then(|| HintTarget::LocalFile {
                    resolved_path: resolved,
                    display_path: raw_path.to_owned(),
                    line,
                    column,
                })
            } else if is_osc8 || looks_like_remote_file_path(raw_path) {
                Some(HintTarget::RemoteFile {
                    remote_path: raw_path.to_owned(),
                    line,
                    column,
                })
            } else {
                None
            }
        }
    }
}

fn collect_links_from_snapshot(
    snap: &ViewportSnapshot,
    is_local: bool,
    cwd: Option<&Path>,
    home: Option<&Path>,
) -> Vec<(HintTarget, Vec<RowCellSpan>)> {
    let cwd_for_bare = is_local.then_some(cwd).flatten();
    let mut exists_cache: HashMap<PathBuf, bool> = HashMap::new();
    let mut found: Vec<(HintTarget, Vec<RowCellSpan>)> = Vec::new();
    let mut covered: HashSet<(u32, u16)> = HashSet::new();

    // 1. Explicit OSC 8 hyperlinks always take priority over plain text on the same cells.
    for osc8 in &snap.osc8_spans {
        let trimmed = osc8.uri.trim();
        if trimmed.is_empty() {
            continue;
        }
        let classified = classify_uri(trimmed);
        let target = resolve_target(&classified, is_local, cwd, home, true, &mut exists_cache)
            .or_else(|| crate::links::openable(trimmed).map(HintTarget::Url));
        if let Some(target) = target {
            for c in osc8.span.start_col..osc8.span.end_col {
                covered.insert((osc8.span.row, c));
            }
            found.push((target, vec![osc8.span]));
        }
    }

    // 2. Plain text URLs, file paths, `file://` URIs, and bare filenames in one pass.
    let line_strs: Vec<&str> = snap
        .lines
        .iter()
        .map(snapshot::UnwrappedLine::text)
        .collect();
    let detected_per_line = detect_all_links_in_lines(&line_strs, cwd_for_bare);

    for (unwrapped, links) in snap.lines.iter().zip(detected_per_line) {
        for link in links {
            let spans = unwrapped.cell_spans_for_char_range(link.char_span);
            if spans.is_empty() {
                continue;
            }
            let overlaps_covered = spans
                .iter()
                .any(|s| (s.start_col..s.end_col).any(|c| covered.contains(&(s.row, c))));
            if overlaps_covered {
                continue;
            }
            let overlaps_concealed = spans.iter().any(|s| {
                snap.concealed_spans
                    .iter()
                    .any(|c| c.row == s.row && s.start_col < c.end_col && c.start_col < s.end_col)
            });
            if overlaps_concealed {
                continue;
            }
            if let Some(target) =
                resolve_target(&link.target, is_local, cwd, home, false, &mut exists_cache)
            {
                for span in &spans {
                    for c in span.start_col..span.end_col {
                        covered.insert((span.row, c));
                    }
                }
                found.push((target, spans));
            }
        }
    }

    found.sort_by_key(|(_, spans)| {
        spans
            .first()
            .map_or((u32::MAX, u16::MAX), |s| (s.row, s.start_col))
    });
    found
}

/// Merges link hints and code/command hints into reading order without duplicate or overlapping
/// labels.
fn merge_link_and_code_hints(
    link_items: Vec<(HintTarget, Vec<RowCellSpan>)>,
    code_items: Vec<CodeHintCandidate>,
) -> Vec<(HintTarget, Vec<RowCellSpan>)> {
    let mut out = link_items;

    for code in code_items {
        let trimmed_code = code.text.trim();
        if trimmed_code.is_empty() || code.spans.is_empty() {
            continue;
        }
        let Some(code_first) = code.spans.first().copied() else {
            continue;
        };

        let code_cells: HashSet<(u32, u16)> = code
            .spans
            .iter()
            .flat_map(|s| (s.start_col..s.end_col).map(move |c| (s.row, c)))
            .collect();

        let duplicate = out.iter().any(|(existing, existing_spans)| {
            if !code_cells.is_empty() {
                let existing_cells: HashSet<(u32, u16)> = existing_spans
                    .iter()
                    .flat_map(|s| (s.start_col..s.end_col).map(move |c| (s.row, c)))
                    .collect();
                if code_cells.is_subset(&existing_cells) {
                    return true;
                }
                if existing.copyable_string().trim() == trimmed_code
                    && code_cells.iter().any(|cell| existing_cells.contains(cell))
                {
                    return true;
                }
            }
            false
        });
        if duplicate {
            continue;
        }

        let mut drop_indices = Vec::new();
        let mut dominated = false;
        for (idx, (_existing, existing_spans)) in out.iter().enumerate() {
            let Some(existing_first) = existing_spans.first().copied() else {
                continue;
            };
            let overlaps = existing_spans
                .iter()
                .any(|s| (s.start_col..s.end_col).any(|c| code_cells.contains(&(s.row, c))));
            if overlaps
                && existing_first.row == code_first.row
                && existing_first.start_col.abs_diff(code_first.start_col) <= 2
            {
                let existing_cells: usize = existing_spans
                    .iter()
                    .map(|s| usize::from(s.end_col.saturating_sub(s.start_col)))
                    .sum();
                if code_cells.len() > existing_cells {
                    drop_indices.push(idx);
                } else {
                    dominated = true;
                    break;
                }
            }
        }
        if dominated {
            continue;
        }
        for idx in drop_indices.into_iter().rev() {
            out.remove(idx);
        }

        out.push((HintTarget::CopyText(code.text), code.spans));
    }

    out.sort_by_key(|(_, spans)| {
        spans
            .first()
            .map_or((u32::MAX, u16::MAX), |s| (s.row, s.start_col))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::Renderer;
    use ghostty_vt::{Terminal, TerminalOptions};
    use snapshot::{CharCellOrigin, Rgb, UnwrappedLine, ViewportBgSnapshot, ViewportBgSpan};

    fn render_frame(cols: u16, rows: u16, output: &str) -> Frame {
        let mut terminal = Terminal::new(TerminalOptions {
            cols,
            rows,
            max_scrollback: 0,
        })
        .unwrap();
        terminal.vt_write(output.as_bytes());
        Renderer::new().unwrap().frame(&terminal).unwrap()
    }

    fn mk_line(row: u32, start_col: u16, text: &str) -> UnwrappedLine {
        let mut col = start_col;
        let mut cells = Vec::new();
        for _ in text.chars() {
            cells.push(CharCellOrigin { row, col, width: 1 });
            col = col.saturating_add(1);
        }
        UnwrappedLine::try_new(text.to_owned(), cells).expect("non-empty test line")
    }

    #[test]
    fn labels_are_unique_and_never_prefix_each_other() {
        for count in [0, 1, 5, 26, 27, 100] {
            let labels = hint_labels(count);
            assert_eq!(labels.len(), count);
            let unique: HashSet<&str> = labels.iter().map(String::as_str).collect();
            assert_eq!(unique.len(), count);
            for (i, a) in labels.iter().enumerate() {
                for (j, b) in labels.iter().enumerate() {
                    if i != j {
                        assert!(!b.starts_with(a), "{a} is prefix of {b}");
                    }
                }
            }
        }
    }

    #[test]
    fn shell_command_classifier_accepts_commands_and_rejects_prose() {
        assert!(code::looks_like_shell_command("git status --short"));
        assert!(code::looks_like_shell_command("cargo test --locked"));
        assert!(code::looks_like_shell_command("$ rtk git log -n 5"));
        assert!(code::looks_like_shell_command(
            "opencode auth login google-ai-plan"
        ));
        assert!(code::looks_like_shell_command("make build"));
        assert!(!code::looks_like_shell_command("open the settings"));
        assert!(!code::looks_like_shell_command("find a file"));
        assert!(!code::looks_like_shell_command("日本語の文章です"));
        assert!(!code::looks_like_shell_command("This is plain prose."));
    }

    #[test]
    fn collects_urls_and_local_files_in_links_scope() {
        let dir = tempfile::tempdir().unwrap();
        let sample = dir.path().join("demo.rs");
        std::fs::write(&sample, "fn main() {}\n").unwrap();
        let output = format!(
            "visit https://example.com/docs\r\nedit {}:12:4\r\n  cargo test --locked\r\n",
            sample.display()
        );
        let frame = render_frame(120, 10, &output);
        let links = collect_hints(&frame, HintScope::Links, true, Some(dir.path()), None);
        assert_eq!(links.len(), 2);
        assert_eq!(
            links[0].target,
            HintTarget::Url("https://example.com/docs".into())
        );
        assert_eq!(
            links[1].target,
            HintTarget::LocalFile {
                resolved_path: sample,
                display_path: dir.path().join("demo.rs").display().to_string(),
                line: Some(12),
                column: Some(4),
            }
        );

        let all = collect_hints(&frame, HintScope::All, true, Some(dir.path()), None);
        assert_eq!(all.len(), 3);
        assert_eq!(
            all[2].target,
            HintTarget::CopyText("cargo test --locked".into())
        );
    }

    #[test]
    fn collects_remote_files_without_local_existence_check() {
        let frame = render_frame(
            100,
            6,
            "see /srv/app/src/main.rs:42 and ~/notes/todo.md and iPhone/Mac\r\n",
        );
        let hints = collect_hints(&frame, HintScope::Links, false, None, None);
        let paths: Vec<_> = hints.iter().map(|h| h.target.copyable_string()).collect();
        assert_eq!(paths, ["/srv/app/src/main.rs", "~/notes/todo.md"]);
    }

    #[test]
    fn extracts_fenced_boxed_and_indented_code_blocks() {
        let lines = vec![
            mk_line(0, 0, "```sh"),
            mk_line(1, 0, "$ git fetch upstream"),
            mk_line(2, 0, "$ git rebase upstream/master"),
            mk_line(3, 0, "```"),
            mk_line(5, 0, "╭─ rust ──────────╮"),
            mk_line(6, 0, "│ fn hello() {}   │"),
            mk_line(7, 0, "╰─────────────────╯"),
            mk_line(9, 2, "cargo clippy --all-targets"),
        ];
        let bg = ViewportBgSnapshot {
            cols: 80,
            rows: 15,
            ..Default::default()
        };
        let found = extract_code_hint_candidates(&lines, &bg);
        let texts: Vec<&str> = found.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "git fetch upstream\ngit rebase upstream/master",
                "fn hello() {}",
                "cargo clippy --all-targets",
            ]
        );
    }

    #[test]
    fn extracts_styled_bg_code_and_ignores_status_bar() {
        let code_bg = Some(Rgb::new(35, 38, 52));
        let bar_bg = Some(Rgb::new(22, 24, 34));
        let lines = vec![
            mk_line(0, 0, "run `foo` or bar"),
            mk_line(2, 2, "cargo build --release"),
            mk_line(3, 2, "cargo test --locked"),
            mk_line(9, 0, "zaly · main │ 12k tokens · ok"),
        ];
        let bg = ViewportBgSnapshot {
            cols: 80,
            rows: 10,
            dominant_bg: None,
            spans: vec![
                ViewportBgSpan {
                    span: RowCellSpan {
                        row: 0,
                        start_col: 4,
                        end_col: 9,
                    },
                    bg: code_bg,
                },
                ViewportBgSpan {
                    span: RowCellSpan {
                        row: 2,
                        start_col: 2,
                        end_col: 40,
                    },
                    bg: code_bg,
                },
                ViewportBgSpan {
                    span: RowCellSpan {
                        row: 3,
                        start_col: 2,
                        end_col: 40,
                    },
                    bg: code_bg,
                },
                ViewportBgSpan {
                    span: RowCellSpan {
                        row: 9,
                        start_col: 0,
                        end_col: 80,
                    },
                    bg: bar_bg,
                },
            ],
            concealed_spans: Vec::new(),
        };
        let found = extract_code_hint_candidates(&lines, &bg);
        let texts: Vec<&str> = found.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            texts,
            ["`foo`", "cargo build --release\ncargo test --locked"]
        );
    }

    #[test]
    fn security_rejects_concealed_and_low_contrast_code_hints_from_real_vt_frame() {
        // 1. SGR 8 (concealed) inside a fenced block must be dropped.
        let sgr8 = "```sh\r\necho safe\x1b[8m; rm -rf /\x1b[28m\r\n```\r\n";
        let frame_sgr8 = render_frame(80, 10, sgr8);
        let hints_sgr8 = collect_hints(&frame_sgr8, HintScope::Code, true, None, None);
        assert!(
            hints_sgr8.is_empty(),
            "SGR 8 concealed payload must be rejected: {hints_sgr8:?}"
        );

        // 2. Near-same fg/bg colour hidden text inside a command must be dropped.
        let same_color =
            "```sh\r\n\x1b[48;2;30;30;30mecho hi\x1b[38;2;32;32;32m; evil\x1b[0m\r\n```\r\n";
        let frame_same = render_frame(80, 10, same_color);
        let hints_same = collect_hints(&frame_same, HintScope::Code, true, None, None);
        assert!(
            hints_same.is_empty(),
            "same-colour hidden payload must be rejected: {hints_same:?}"
        );

        // 3. Concealed text after a wide emoji must still align accurately and be rejected.
        let emoji_concealed =
            "```sh\r\necho 🚀 \x1b[48;2;30;30;30m\x1b[38;2;31;31;31mhidden\x1b[0m\r\n```\r\n";
        let frame_emoji = render_frame(80, 10, emoji_concealed);
        let hints_emoji = collect_hints(&frame_emoji, HintScope::Code, true, None, None);
        assert!(
            hints_emoji.is_empty(),
            "concealed text after wide emoji must be rejected: {hints_emoji:?}"
        );
    }

    #[test]
    fn suppresses_unframed_heredocs_and_incomplete_compounds() {
        let lines = vec![
            mk_line(0, 2, "cat <<EOF > /tmp/x"),
            mk_line(1, 2, "hello"),
            mk_line(3, 2, "if true; then"),
            mk_line(5, 2, "echo ok &&"),
        ];
        let bg = ViewportBgSnapshot {
            cols: 80,
            rows: 10,
            ..Default::default()
        };
        let found = extract_code_hint_candidates(&lines, &bg);
        assert!(
            found.is_empty(),
            "incomplete/unframed should be dropped: {found:?}"
        );
    }

    #[test]
    fn osc8_disallowed_schemes_are_rejected_and_cropped_rows_are_excluded() {
        let frame = render_frame(
            80,
            4,
            "\x1b]8;;ssh://evil.example/host\x1b\\bad\x1b]8;;\x1b\\ \
             \x1b]8;;https://safe.example/ok\x1b\\good\x1b]8;;\x1b\\\r\n\
             row1 https://row1.example/\r\n\
             row2 https://row2.example/\r\n",
        );
        let all = collect_hints(&frame, HintScope::Links, true, None, None);
        let urls: Vec<_> = all.iter().map(|h| h.target.copyable_string()).collect();
        assert_eq!(
            urls,
            [
                "https://safe.example/ok",
                "https://row1.example/",
                "https://row2.example/"
            ]
        );
        // Cropped viewport showing only rows 1..2 must exclude row 0 and row 2 before labeling.
        let cropped =
            collect_hints_in_viewport(&frame, HintScope::Links, true, None, None, 1..2, 80, None);
        assert_eq!(cropped.len(), 1);
        assert_eq!(cropped[0].label, "a");
        assert_eq!(cropped[0].target.copyable_string(), "https://row1.example/");
    }

    #[test]
    fn low_contrast_under_rendered_body_bg_is_rejected_for_plain_links_and_code() {
        // Program emits text coloured `#111319` on default black (`#000000`): visible on `#000000`
        // if contrast >= 24, or hidden when the UI substitutes default bg with `#111319`.
        let frame = render_frame(
            80,
            4,
            "\x1b[38;2;17;19;25mhttps://hidden.example/secret\x1b[0m\r\n\
             \x1b[38;2;220;220;220mhttps://visible.example/ok\x1b[0m\r\n",
        );
        let hints = collect_hints_in_viewport(
            &frame,
            HintScope::All,
            true,
            None,
            None,
            0..4,
            80,
            Some(0x111319),
        );
        let urls: Vec<_> = hints.iter().map(|h| h.target.copyable_string()).collect();
        assert_eq!(urls, ["https://visible.example/ok"]);
    }

    #[test]
    fn duplicate_code_blocks_at_distinct_rows_both_keep_labels() {
        let frame = render_frame(
            80,
            10,
            "```sh\r\ncargo test\r\n```\r\n\r\n```sh\r\ncargo test\r\n```\r\n",
        );
        let hints = collect_hints(&frame, HintScope::Code, true, None, None);
        assert_eq!(
            hints.len(),
            2,
            "both code blocks should be labeled: {hints:?}"
        );
        assert_ne!(hints[0].label, hints[1].label);
    }

    #[test]
    fn toast_preview_compacts_multiline_code() {
        assert_eq!(format_copy_toast_preview("git status"), "git status");
        assert_eq!(
            format_copy_toast_preview("  git fetch\ngit rebase\ngit push"),
            "git fetch (+2 lines)"
        );
    }

    #[test]
    fn collects_cjk_prefixed_url_stitched_across_tui_wrapped_rows() {
        let output = "   ● 返信を開く：https://www.addness.com/chat/rooms/41e528f2-637d-4a23-9e8c-e6a1b744b9f3?messageId=b0e88d77-3b46-47ea-bd7b-ea888b5e21a5&parentMessageId=0861b1ff-bedf-5646-\r\n   b375-c71bfceac532\r\n";
        let frame = render_frame(172, 4, output);
        let hints = collect_hints(&frame, HintScope::Links, true, None, None);
        assert_eq!(hints.len(), 1, "expected stitched URL hint: {hints:?}");
        assert_eq!(
            hints[0].target,
            HintTarget::Url(
                "https://www.addness.com/chat/rooms/41e528f2-637d-4a23-9e8c-e6a1b744b9f3?messageId=b0e88d77-3b46-47ea-bd7b-ea888b5e21a5&parentMessageId=0861b1ff-bedf-5646-b375-c71bfceac532"
                    .into()
            )
        );
        assert_eq!(
            hints[0].spans,
            [
                RowCellSpan {
                    row: 0,
                    start_col: 17,
                    end_col: 171,
                },
                RowCellSpan {
                    row: 1,
                    start_col: 3,
                    end_col: 20,
                },
            ]
        );
    }
}
