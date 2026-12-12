//! Viewport snapshot extraction from a rendered terminal [`Frame`] for keyboard link & code hints.
use crate::terminal::Frame;
use std::collections::HashMap;
use std::ops::Range;

/// 24-bit RGB colour unpacked from a `Frame` cell colour (`0x00RRGGBB`).
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    #[inline]
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    #[inline]
    pub const fn from_u32(color: u32) -> Self {
        Self {
            r: ((color >> 16) & 0xff) as u8,
            g: ((color >> 8) & 0xff) as u8,
            b: (color & 0xff) as u8,
        }
    }
}

/// Inclusive-start, exclusive-end column span on a single viewport row.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct RowCellSpan {
    pub row: u32,
    pub start_col: u16,
    pub end_col: u16,
}

/// Origin cell of one Unicode character inside an [`UnwrappedLine`].
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct CharCellOrigin {
    pub row: u32,
    pub col: u16,
    pub width: u8,
}

/// Logical line unwrapped across VT soft-wraps (and optionally TUI gutter continuations),
/// preserving exact per-character viewport cell coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnwrappedLine {
    text: String,
    char_cells: Vec<CharCellOrigin>,
}

impl UnwrappedLine {
    pub fn try_new(text: String, char_cells: Vec<CharCellOrigin>) -> Option<Self> {
        let char_count = text.chars().count();
        if char_count == 0 || char_cells.len() != char_count {
            return None;
        }
        Some(Self { text, char_cells })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn char_cells(&self) -> &[CharCellOrigin] {
        &self.char_cells
    }

    /// Converts a Unicode character range into one or more per-row [`RowCellSpan`]s.
    #[must_use]
    pub fn cell_spans_for_char_range(&self, char_range: Range<usize>) -> Vec<RowCellSpan> {
        let mut spans: Vec<RowCellSpan> = Vec::new();
        let end = char_range.end.min(self.char_cells.len());
        if char_range.start >= end {
            return spans;
        }
        for cell in &self.char_cells[char_range.start..end] {
            let cell_end = cell.col.saturating_add(u16::from(cell.width.max(1)));
            if let Some(last) = spans.last_mut()
                && last.row == cell.row
                && cell.col <= last.end_col
            {
                last.end_col = last.end_col.max(cell_end);
            } else {
                spans.push(RowCellSpan {
                    row: cell.row,
                    start_col: cell.col,
                    end_col: cell_end,
                });
            }
        }
        spans
    }
}

/// An OSC 8 hyperlink span on a single viewport row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Osc8Span {
    pub uri: String,
    pub span: RowCellSpan,
}

/// A contiguous horizontal span of cells sharing a non-dominant background colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewportBgSpan {
    pub span: RowCellSpan,
    /// `None` means the terminal default background (non-dominant when a TUI paints an explicit
    /// base background over the rest of the viewport).
    pub bg: Option<Rgb>,
}

/// Visible viewport background summary used to locate styled code blocks and inline code spans.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ViewportBgSnapshot {
    pub cols: u16,
    pub rows: u16,
    pub dominant_bg: Option<Rgb>,
    pub spans: Vec<ViewportBgSpan>,
    /// Cell spans containing concealed (`SGR 8` / `invisible`) or near-zero-contrast glyphs.
    pub concealed_spans: Vec<RowCellSpan>,
}

/// Complete single-pass viewport snapshot used by link and code hint collectors.
#[derive(Debug, Clone, Default)]
pub struct ViewportSnapshot {
    /// Logical lines stitched across both VT soft-wraps and TUI gutter continuations (for links).
    pub lines: Vec<UnwrappedLine>,
    /// Logical lines stitched across VT soft-wraps only, preserving hard line breaks (for code).
    pub soft_wrapped_lines: Vec<UnwrappedLine>,
    /// Explicit OSC 8 hyperlink spans across the viewport.
    pub osc8_spans: Vec<Osc8Span>,
    /// Cell spans containing concealed (`SGR 8` / `invisible`) or near-zero-contrast glyphs
    /// (evaluated against the effective rendered body background).
    pub concealed_spans: Vec<RowCellSpan>,
    /// Optional background & concealed-cell summary (populated when code hints are requested).
    pub bg: Option<ViewportBgSnapshot>,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum RowPrefix {
    Guttered { glyph: char, col: u16 },
    Indented { cols: u16 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RowBody {
    Blank,
    Content {
        prefix: RowPrefix,
        range: Range<usize>,
        trimmed_end_col: u16,
    },
}

struct RawViewportRow {
    row: u32,
    chars: Vec<(char, u16, u8)>,
    vt_wraps_next: bool,
    body: RowBody,
}

impl RawViewportRow {
    fn content_str(&self) -> String {
        match &self.body {
            RowBody::Blank => String::new(),
            RowBody::Content { range, .. } => self.chars[range.clone()]
                .iter()
                .map(|(ch, _, _)| *ch)
                .collect(),
        }
    }

    fn content_start_idx(&self) -> usize {
        match &self.body {
            RowBody::Blank => self.chars.len(),
            RowBody::Content { range, .. } => range.start,
        }
    }

    fn trimmed_end_idx(&self) -> usize {
        match &self.body {
            RowBody::Blank => 0,
            RowBody::Content { range, .. } => range.end,
        }
    }
}

#[inline]
fn is_tui_gutter_char(ch: char) -> bool {
    matches!(
        ch,
        '│' | '┃' | '║' | '▏' | '▎' | '▍' | '▌' | '┆' | '┇' | '┊' | '┋' | '|'
    )
}

#[inline]
fn is_path_or_url_continuation_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
        || matches!(
            ch,
            '_' | '-' | '.' | '/' | '~' | '%' | '+' | '@' | ':' | '=' | '&' | '?' | '#' | ','
        )
        || (!ch.is_ascii() && !ch.is_whitespace() && !is_tui_gutter_char(ch) && ch != '•')
}

fn should_stitch_tui_rows(prev: &RawViewportRow, next: &RawViewportRow, cols: u16) -> bool {
    if prev.vt_wraps_next {
        return true;
    }
    let (
        RowBody::Content {
            prefix: prev_prefix,
            trimmed_end_col: prev_trimmed_end_col,
            ..
        },
        RowBody::Content {
            prefix: next_prefix,
            ..
        },
    ) = (&prev.body, &next.body)
    else {
        return false;
    };

    match (*prev_prefix, *next_prefix) {
        (
            RowPrefix::Guttered { glyph: g1, col: c1 },
            RowPrefix::Guttered { glyph: g2, col: c2 },
        ) if g1 == g2 && c1 == c2 => {}
        (RowPrefix::Indented { cols: i1 }, RowPrefix::Indented { cols: i2 })
            if i2 >= i1 && i2 <= i1.saturating_add(6) => {}
        _ => return false,
    }

    let near_wrap_edge = prev_trimmed_end_col.saturating_add(16) >= cols
        || u32::from(*prev_trimmed_end_col) * 100 >= u32::from(cols.max(1)) * 55;
    if !near_wrap_edge {
        return false;
    }

    let prev_content = prev.content_str();
    let next_content = next.content_str();

    let trailing_token = prev_content
        .rsplit(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>' | '|'))
        .next()
        .unwrap_or("");
    let trailing_clean = trailing_token.trim_start_matches(['(', '[', '{']);
    let looks_like_path_or_url = trailing_clean.contains('/') || trailing_clean.contains("://");
    if !looks_like_path_or_url {
        return false;
    }
    let Some(last_ch) = trailing_clean.chars().last() else {
        return false;
    };
    if !is_path_or_url_continuation_char(last_ch) || matches!(last_ch, ',' | ';' | '!' | '?') {
        return false;
    }

    let Some(first_ch) = next_content.chars().next() else {
        return false;
    };
    if !is_path_or_url_continuation_char(first_ch) {
        return false;
    }
    if next_content.starts_with("- ")
        || next_content.starts_with("* ")
        || next_content.starts_with("# ")
        || next_content.starts_with("$ ")
        || next_content.starts_with("> ")
        || next_content.starts_with("http://")
        || next_content.starts_with("https://")
        || next_content.starts_with("file://")
        || next_content.starts_with("~/")
        || next_content.starts_with("./")
        || next_content.starts_with("../")
    {
        return false;
    }
    if first_ch == '/' && prev_trimmed_end_col.saturating_add(8) < cols {
        return false;
    }

    true
}

fn stitch_row_group(rows: &[RawViewportRow]) -> Option<UnwrappedLine> {
    if rows.is_empty() {
        return None;
    }
    let mut text = String::new();
    let mut char_cells = Vec::new();

    for (idx, r) in rows.iter().enumerate() {
        let start_idx = if idx == 0 || rows[idx - 1].vt_wraps_next {
            0
        } else {
            r.content_start_idx()
        };
        let end_idx = if r.vt_wraps_next {
            r.chars.len()
        } else {
            r.trimmed_end_idx()
        };
        if start_idx >= end_idx {
            continue;
        }
        for &(ch, c, w) in &r.chars[start_idx..end_idx] {
            text.push(ch);
            char_cells.push(CharCellOrigin {
                row: r.row,
                col: c,
                width: w,
            });
        }
    }

    UnwrappedLine::try_new(text, char_cells)
}

fn build_raw_row(frame: &Frame, row_idx: usize) -> RawViewportRow {
    let row = row_idx as u32;
    let cells = &frame.cells[row_idx];
    let vt_wraps_next =
        row_idx + 1 < frame.cells.len() && frame.wrapped.get(row_idx).copied().unwrap_or(false);

    let mut chars: Vec<(char, u16, u8)> = Vec::with_capacity(cells.len());
    for (col_idx, cell) in cells.iter().enumerate() {
        if cell.spacer_tail {
            continue;
        }
        let Ok(col) = u16::try_from(col_idx) else {
            break;
        };
        let width: u8 = if cells.get(col_idx + 1).is_some_and(|next| next.spacer_tail) {
            2
        } else {
            1
        };
        if cell.text.is_empty() {
            chars.push((' ', col, width));
        } else {
            for ch in cell.text.chars() {
                chars.push((ch, col, width));
            }
        }
    }

    let mut trimmed_end_idx = chars.len();
    while trimmed_end_idx > 0 && chars[trimmed_end_idx - 1].0.is_whitespace() {
        trimmed_end_idx -= 1;
    }
    let trimmed_end_col = if trimmed_end_idx > 0 {
        let (_, c, w) = chars[trimmed_end_idx - 1];
        c.saturating_add(u16::from(w))
    } else {
        0
    };

    let mut i = 0usize;
    while i < trimmed_end_idx && chars[i].0 == ' ' {
        i += 1;
    }
    let indent_cols = chars.get(i).map_or(0, |&(_, c, _)| c);

    let body = if trimmed_end_idx == 0 {
        RowBody::Blank
    } else if i < trimmed_end_idx
        && indent_cols <= 16
        && is_tui_gutter_char(chars[i].0)
        && chars.get(i + 1).is_some_and(|&(next, _, _)| next == ' ')
    {
        let prefix = RowPrefix::Guttered {
            glyph: chars[i].0,
            col: chars[i].1,
        };
        let mut j = i + 1;
        while j < trimmed_end_idx && chars[j].0 == ' ' {
            j += 1;
        }
        if j < trimmed_end_idx {
            RowBody::Content {
                prefix,
                range: j..trimmed_end_idx,
                trimmed_end_col,
            }
        } else {
            RowBody::Blank
        }
    } else if i < trimmed_end_idx {
        RowBody::Content {
            prefix: RowPrefix::Indented { cols: indent_cols },
            range: i..trimmed_end_idx,
            trimmed_end_col,
        }
    } else {
        RowBody::Blank
    };

    RawViewportRow {
        row,
        chars,
        vt_wraps_next,
        body,
    }
}

fn collect_osc8_spans(frame: &Frame) -> Vec<Osc8Span> {
    let mut out = Vec::new();
    for (row_idx, cells) in frame.cells.iter().enumerate() {
        let row = row_idx as u32;
        let mut active: Option<(String, u16, u16)> = None;
        for (col_idx, cell) in cells.iter().enumerate() {
            let Ok(col) = u16::try_from(col_idx) else {
                break;
            };
            let cell_end = col.saturating_add(1);
            match (&mut active, cell.link.as_deref()) {
                (Some((uri, _, end_col)), Some(link)) if uri == link && col == *end_col => {
                    *end_col = cell_end;
                }
                (_, Some(link)) => {
                    if let Some((uri, start_col, end_col)) = active.take() {
                        out.push(Osc8Span {
                            uri,
                            span: RowCellSpan {
                                row,
                                start_col,
                                end_col,
                            },
                        });
                    }
                    active = Some((link.to_owned(), col, cell_end));
                }
                (_, None) => {
                    if let Some((uri, start_col, end_col)) = active.take() {
                        out.push(Osc8Span {
                            uri,
                            span: RowCellSpan {
                                row,
                                start_col,
                                end_col,
                            },
                        });
                    }
                }
            }
        }
        if let Some((uri, start_col, end_col)) = active.take() {
            out.push(Osc8Span {
                uri,
                span: RowCellSpan {
                    row,
                    start_col,
                    end_col,
                },
            });
        }
    }
    out
}

fn collect_concealed_spans_in_rows(
    frame: &Frame,
    rows: Range<usize>,
    rendered_body_bg: Option<u32>,
) -> Vec<RowCellSpan> {
    let body_u32 = rendered_body_bg.unwrap_or(frame.bg);
    let tint = |c: u32| if c == frame.bg { body_u32 } else { c };
    let mut concealed_spans: Vec<RowCellSpan> = Vec::new();
    let end = rows.end.min(frame.cells.len());

    for row_idx in rows.start..end {
        let cells = &frame.cells[row_idx];
        let row = row_idx as u32;
        let mut active_concealed: Option<(u16, u16)> = None;

        for (col_idx, cell) in cells.iter().enumerate() {
            let Ok(col) = u16::try_from(col_idx) else {
                break;
            };
            let width: u16 = if !cell.spacer_tail
                && cells.get(col_idx + 1).is_some_and(|next| next.spacer_tail)
            {
                2
            } else {
                1
            };
            let cell_end = col.saturating_add(width);

            // Track concealed (`SGR 8` / `invisible`) or near-zero-contrast non-whitespace cells
            // using the exact rendered fg/bg after body-background substitution.
            let has_non_ws_glyph = !cell.spacer_tail && !cell.text.trim().is_empty();
            let eff_fg = Rgb::from_u32(tint(cell.fg));
            let eff_bg = Rgb::from_u32(tint(cell.bg));
            let max_channel_diff = eff_fg
                .r
                .abs_diff(eff_bg.r)
                .max(eff_fg.g.abs_diff(eff_bg.g))
                .max(eff_fg.b.abs_diff(eff_bg.b));
            let low_contrast_threshold = if cell.style.faint { 36 } else { 24 };
            let is_concealed = (!cell.spacer_tail && cell.style.invisible)
                || (has_non_ws_glyph && max_channel_diff < low_contrast_threshold);

            if is_concealed {
                match active_concealed {
                    Some((s, e)) if col <= e => {
                        active_concealed = Some((s.min(col), e.max(cell_end)));
                    }
                    Some((s, e)) => {
                        concealed_spans.push(RowCellSpan {
                            row,
                            start_col: s,
                            end_col: e,
                        });
                        active_concealed = Some((col, cell_end));
                    }
                    None => active_concealed = Some((col, cell_end)),
                }
            } else if !cell.spacer_tail
                && let Some((s, e)) = active_concealed.take()
            {
                concealed_spans.push(RowCellSpan {
                    row,
                    start_col: s,
                    end_col: e,
                });
            }
        }
        if let Some((s, e)) = active_concealed.take() {
            concealed_spans.push(RowCellSpan {
                row,
                start_col: s,
                end_col: e,
            });
        }
    }
    concealed_spans
}

fn build_bg_snapshot(frame: &Frame, concealed_spans: Vec<RowCellSpan>) -> ViewportBgSnapshot {
    let cols = frame.cols;
    let rows = frame.rows.min(frame.cells.len() as u16);
    if cols == 0 || rows == 0 {
        return ViewportBgSnapshot {
            cols,
            rows,
            dominant_bg: None,
            spans: Vec::new(),
            concealed_spans,
        };
    }

    let default_bg = Rgb::from_u32(frame.bg);
    let mut counts: HashMap<Option<Rgb>, usize> = HashMap::new();
    let mut edge_counts: HashMap<Option<Rgb>, usize> = HashMap::new();
    let mut raw_runs: Vec<ViewportBgSpan> = Vec::new();

    for (row_idx, cells) in frame.cells.iter().enumerate() {
        let row = row_idx as u32;
        let mut active: Option<(u16, u16, Option<Rgb>)> = None;

        for (col_idx, cell) in cells.iter().enumerate() {
            let Ok(col) = u16::try_from(col_idx) else {
                break;
            };

            if cell.style.inverse {
                if let Some((start_col, end_col, bg)) = active.take() {
                    raw_runs.push(ViewportBgSpan {
                        span: RowCellSpan {
                            row,
                            start_col,
                            end_col,
                        },
                        bg,
                    });
                }
                continue;
            }

            let bg_norm = cell
                .explicit_bg
                .then(|| Rgb::from_u32(cell.bg))
                .filter(|&c| c != default_bg);
            *counts.entry(bg_norm).or_insert(0) += 1;
            if col == 0 || col.saturating_add(1) == cols {
                *edge_counts.entry(bg_norm).or_insert(0) += 1;
            }

            match active {
                Some((start_col, end_col, prev_bg)) if prev_bg == bg_norm && col == end_col => {
                    active = Some((start_col, col.saturating_add(1), prev_bg));
                }
                _ => {
                    if let Some((start_col, end_col, prev_bg)) = active.take() {
                        raw_runs.push(ViewportBgSpan {
                            span: RowCellSpan {
                                row,
                                start_col,
                                end_col,
                            },
                            bg: prev_bg,
                        });
                    }
                    active = Some((col, col.saturating_add(1), bg_norm));
                }
            }
        }

        if let Some((start_col, end_col, prev_bg)) = active.take() {
            raw_runs.push(ViewportBgSpan {
                span: RowCellSpan {
                    row,
                    start_col,
                    end_col,
                },
                bg: prev_bg,
            });
        }
    }

    let total_counted: usize = counts.values().sum();
    let none_count = counts.get(&None).copied().unwrap_or(0);
    let dominant_bg = if none_count > 0
        && (none_count >= usize::from(cols / 2).max(1)
            || none_count.saturating_mul(4) >= total_counted)
    {
        None
    } else {
        counts
            .into_iter()
            .max_by(|(bg_a, count_a), (bg_b, count_b)| {
                let edge_a = edge_counts.get(bg_a).copied().unwrap_or(0);
                let edge_b = edge_counts.get(bg_b).copied().unwrap_or(0);
                let key_a = (
                    edge_a,
                    *count_a,
                    bg_a.is_none(),
                    std::cmp::Reverse(bg_a.map(|c| (c.r, c.g, c.b))),
                );
                let key_b = (
                    edge_b,
                    *count_b,
                    bg_b.is_none(),
                    std::cmp::Reverse(bg_b.map(|c| (c.r, c.g, c.b))),
                );
                key_a.cmp(&key_b)
            })
            .map(|(bg, _)| bg)
            .unwrap_or(None)
    };

    let spans = raw_runs
        .into_iter()
        .filter(|run| run.bg != dominant_bg)
        .collect();

    ViewportBgSnapshot {
        cols,
        rows,
        dominant_bg,
        spans,
        concealed_spans,
    }
}

/// Builds a [`ViewportSnapshot`] from a rendered [`Frame`].
#[must_use]
pub fn build_viewport_snapshot(frame: &Frame, include_bg: bool) -> ViewportSnapshot {
    build_viewport_snapshot_with_body_bg(frame, include_bg, None)
}

/// Builds a [`ViewportSnapshot`] using `rendered_body_bg` (the substituted pane body colour drawn
/// in place of `frame.bg`) for concealed/low-contrast detection so extraction matches the rendered
/// pixels.
#[must_use]
pub fn build_viewport_snapshot_with_body_bg(
    frame: &Frame,
    include_bg: bool,
    rendered_body_bg: Option<u32>,
) -> ViewportSnapshot {
    if frame.cols == 0 || frame.cells.is_empty() {
        return ViewportSnapshot::default();
    }

    let raw_rows: Vec<RawViewportRow> = (0..frame.cells.len())
        .map(|row_idx| build_raw_row(frame, row_idx))
        .collect();

    // 1. TUI-stitched logical lines (VT soft-wraps + TUI box-gutter continuations) for links.
    let mut lines = Vec::new();
    let mut i = 0usize;
    while i < raw_rows.len() {
        let mut end = i;
        while end + 1 < raw_rows.len()
            && should_stitch_tui_rows(&raw_rows[end], &raw_rows[end + 1], frame.cols)
        {
            end += 1;
        }
        if let Some(unwrapped) = stitch_row_group(&raw_rows[i..=end]) {
            lines.push(unwrapped);
        }
        i = end + 1;
    }

    // 2. Strictly VT soft-wrapped lines (hard line breaks preserved) for code block extraction.
    let mut soft_wrapped_lines = Vec::new();
    let mut j = 0usize;
    while j < raw_rows.len() {
        let mut end = j;
        while end + 1 < raw_rows.len() && raw_rows[end].vt_wraps_next {
            end += 1;
        }
        if let Some(unwrapped) = stitch_row_group(&raw_rows[j..=end]) {
            soft_wrapped_lines.push(unwrapped);
        }
        j = end + 1;
    }

    let osc8_spans = collect_osc8_spans(frame);
    let concealed_spans =
        collect_concealed_spans_in_rows(frame, 0..frame.cells.len(), rendered_body_bg);
    let bg = include_bg.then(|| build_bg_snapshot(frame, concealed_spans.clone()));

    ViewportSnapshot {
        lines,
        soft_wrapped_lines,
        osc8_spans,
        concealed_spans,
        bg,
    }
}

/// Builds only the single TUI-stitched logical line (and its concealed spans) containing `row_idx`,
/// so pointer hover detection stays O(1 logical line) instead of scanning the entire viewport.
#[must_use]
pub fn build_line_snapshot_at(
    frame: &Frame,
    row_idx: usize,
    rendered_body_bg: Option<u32>,
) -> Option<(UnwrappedLine, Vec<RowCellSpan>)> {
    if frame.cols == 0 || row_idx >= frame.cells.len() {
        return None;
    }
    let mut group = std::collections::VecDeque::new();
    group.push_back(build_raw_row(frame, row_idx));

    let mut first = row_idx;
    while first > 0 {
        let prev = build_raw_row(frame, first - 1);
        if should_stitch_tui_rows(&prev, group.front()?, frame.cols) {
            group.push_front(prev);
            first -= 1;
        } else {
            break;
        }
    }

    let mut last = row_idx;
    while last + 1 < frame.cells.len() {
        let next = build_raw_row(frame, last + 1);
        if should_stitch_tui_rows(group.back()?, &next, frame.cols) {
            group.push_back(next);
            last += 1;
        } else {
            break;
        }
    }

    let rows: Vec<RawViewportRow> = group.into_iter().collect();
    let line = stitch_row_group(&rows)?;
    let concealed = collect_concealed_spans_in_rows(frame, first..last + 1, rendered_body_bg);
    Some((line, concealed))
}
