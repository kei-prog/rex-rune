//! Links in a rendered frame: OSC 8 hyperlinks, plain URLs and local paths.
use crate::{
    settings::recent_paths,
    terminal::{Cell, Frame},
};
use std::ops::Range;

/// Plain-text URL prefixes, lowercase.
const PREFIXES: [&str; 4] = ["https://", "http://", "ftp://", "mailto:"];
/// URL schemes the desktop may open directly. File links require separate consent.
const SCHEMES: [&str; 4] = ["https", "http", "ftp", "mailto"];
// At most three bytes of percent encoding per byte of a local path.
const FILE_URI_MAX: usize = recent_paths::PATH_MAX * 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Url(String),
    App(AppUri),
    LocalPath(String),
}

impl Target {
    pub fn as_str(&self) -> &str {
        match self {
            Self::App(uri) => uri.as_str(),
            Self::Url(s) | Self::LocalPath(s) => s,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub target: Target,
    /// First and last cell it covers, as `row * cols + col` frame indices.
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Copy, Default)]
pub struct LinkOptions {
    pub files: bool,
    pub apps: bool,
}

impl LinkOptions {
    fn destination(self, raw: &str) -> Option<Target> {
        if self.files
            && let Some(path) = file_uri(raw)
        {
            return Some(Target::LocalPath(path));
        }
        if self.apps {
            return AppUri::parse(raw).map(Target::App);
        }
        None
    }
}

impl Frame {
    /// The link drawn over cell `index` (`row * cols + col`), if it may be opened. An OSC 8
    /// hyperlink wins over text; a URL in text may continue across soft-wrapped rows.
    pub fn link_at(&self, index: usize) -> Option<Link> {
        self.link_at_with(index, LinkOptions::default())
    }

    /// Only the client knows whether this pane may offer local file actions.
    /// Recognition is purely textual, even when the path points to a mount.
    pub fn link_at_with(&self, index: usize, options: LinkOptions) -> Option<Link> {
        let cols = self.cols as usize;
        let row = index.checked_div(cols)?;
        self.cells.get(row)?.get(index % cols)?;
        let wrapped = |r: usize| self.wrapped.get(r).copied().unwrap_or(false);
        let mut first = row;
        while first > 0 && wrapped(first - 1) {
            first -= 1;
        }
        let mut last = row;
        while last + 1 < self.cells.len() && wrapped(last) {
            last += 1;
        }
        // The logical line, one entry per character: the second half of a wide one is skipped.
        let cells: Vec<(usize, &Cell)> = (first..=last)
            .flat_map(|r| {
                self.cells[r]
                    .iter()
                    .enumerate()
                    .map(move |(c, cell)| (r * cols + c, cell))
            })
            .filter(|(_, cell)| !cell.spacer_tail)
            .collect();
        let at = cells.iter().rposition(|&(i, _)| i <= index)?;
        // The last index a character covers, its wide tail included.
        let end_of = |k: usize| cells.get(k + 1).map_or(last * cols + cols - 1, |c| c.0 - 1);

        if let Some(target) = &cells[at].1.link {
            let destination = openable(target)
                .map(Target::Url)
                .or_else(|| options.destination(target))?;
            let same = |(_, c): &(usize, &Cell)| c.link.as_ref() == Some(target);
            let start = cells[..at]
                .iter()
                .rposition(|c| !same(c))
                .map_or(0, |k| k + 1);
            let end = cells[at..]
                .iter()
                .position(|c| !same(c))
                .map_or(cells.len(), |k| at + k);
            return Some(Link {
                target: destination,
                start: cells[start].0,
                end: end_of(end - 1),
            });
        }

        let mut text = String::new();
        let mut offsets = Vec::with_capacity(cells.len());
        for (_, cell) in &cells {
            offsets.push(text.len());
            text.push_str(if cell.text.is_empty() {
                " "
            } else {
                &cell.text
            });
        }
        let byte = offsets[at];
        let (found, target) =
            if let Some(range) = find_urls(&text).into_iter().find(|r| r.contains(&byte)) {
                let url = openable(&text[range.clone()])?;
                (range, Target::Url(url))
            } else if options.files || options.apps {
                let range = token_range(&text, byte)?;
                let raw = &text[range.clone()];
                let target = if raw.starts_with('/') {
                    (options.files && valid_path(raw)).then(|| Target::LocalPath(raw.to_owned()))?
                } else {
                    options.destination(raw)?
                };
                (range, target)
            } else {
                return None;
            };
        let start = offsets.partition_point(|&o| o < found.start);
        let end = offsets.partition_point(|&o| o < found.end);
        // Never join text to an OSC 8 label or reinterpret part of a refused link.
        if !matches!(target, Target::Url(_))
            && cells[start..end].iter().any(|(_, c)| c.link.is_some())
        {
            return None;
        }
        Some(Link {
            target,
            start: cells[start].0,
            end: end_of(end - 1),
        })
    }
}

/// Match a whole token. In particular, never extract /path from another URI.
fn token_range(text: &str, byte: usize) -> Option<Range<usize>> {
    // Paired quotes delimit a literal absolute path, including any spaces.
    if let Some((i, quote)) = text[..byte].rmatch_indices(['\'', '"', '`']).next()
        && text[i + 1..].starts_with('/')
    {
        let start = i + 1;
        let end = start + text[start..].find(quote)?;
        return (byte < end && end - start <= recent_paths::PATH_MAX).then_some(start..end);
    }
    let start = text[..byte]
        .rmatch_indices(stops)
        .next()
        .map_or(0, |(i, sep)| i + sep.len());
    let start = text.len() - text[start..].trim_start_matches(['(', '[', '{']).len();
    let end = text[byte..].find(stops).map_or(text.len(), |i| byte + i);
    if start > byte || end == byte {
        return None;
    }
    let token = &text[start..end];
    if token.starts_with('/') {
        if token.len() > recent_paths::PATH_MAX {
            return None;
        }
    } else if token
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
    {
        if token.len() > FILE_URI_MAX || token.contains(['?', '#']) {
            return None;
        }
    } else if token.len() > recent_paths::PATH_MAX || !token.contains("://") {
        return None;
    }
    let trimmed = trim(text, start, end);
    if text[..trimmed].ends_with('/') && text[trimmed..end].starts_with('.') {
        return None;
    }
    let end = trimmed;
    (byte < end).then_some(start..end)
}

fn valid_path(path: &str) -> bool {
    recent_paths::valid(path)
        && path.len() > 1
        && !path.contains("//")
        && !path.contains('\\')
        && !path
            .split('/')
            .any(|part| matches!(part, "." | "..") || part.trim() != part)
}

/// Accept local authorities only. Decode once, without the URL parser's
/// normalization of dot segments, backslashes or control characters.
fn file_uri(raw: &str) -> Option<String> {
    if raw.len() > FILE_URI_MAX {
        return None;
    }
    let (scheme, rest) = raw.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file")
        || raw.chars().any(recent_paths::refused)
        || raw.contains(['?', '#', '\\'])
    {
        return None;
    }
    let path = if let Some(rest) = rest.strip_prefix("//") {
        let (host, path) = rest.split_at(rest.find('/')?);
        if !host.is_empty()
            && !host.eq_ignore_ascii_case("localhost")
            && !host.eq_ignore_ascii_case(gethostname::gethostname().to_str()?)
        {
            return None;
        }
        path
    } else {
        rest
    };
    if !path.starts_with('/') {
        return None;
    }
    let path = decode(path, true)?;
    valid_path(&path).then_some(path)
}

fn decode(raw: &str, reject_slash: bool) -> Option<String> {
    let mut decoded = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hi = char::from(bytes.next()?).to_digit(16)?;
            let lo = char::from(bytes.next()?).to_digit(16)?;
            let octet = (hi * 16 + lo) as u8;
            if reject_slash && octet == b'/' {
                return None;
            }
            decoded.push(octet);
        } else {
            decoded.push(b);
        }
    }
    String::from_utf8(decoded).ok()
}

/// A hierarchical desktop URI, kept distinct from direct URLs and local files.
/// Show and dispatch the same ASCII spelling, including any percent escapes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppUri(String);

impl AppUri {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn parse(raw: &str) -> Option<Self> {
        if raw.len() > recent_paths::PATH_MAX
            || !raw.bytes().all(|b| b.is_ascii_graphic())
            || raw.contains('\\')
            || decode(raw, false)?.chars().any(recent_paths::refused)
        {
            return None;
        }
        let (scheme, rest) = raw.split_once("://")?;
        let url = url::Url::parse(raw).ok()?;
        let authority = rest.split(['/', '?', '#']).next()?;
        if SCHEMES.contains(&url.scheme())
            || matches!(
                url.scheme(),
                "file"
                    | "data"
                    | "javascript"
                    | "vbscript"
                    | "blob"
                    | "about"
                    | "resource"
                    | "command"
                    | "shell"
            )
            // A printed rex:// link would reach this client through the desktop and move
            // it to another session. Session links open only from outside the terminal.
            || url.scheme() == crate::session_link::SCHEME
            || url.password().is_some()
            || url.username().starts_with('-')
            || url.host_str()?.starts_with('-')
            || !authority.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:@[]+".contains(&b))
            // A plain SSH link identifies a destination, never a command.
            || (url.scheme() == "ssh" && !matches!(&rest[authority.len()..], "" | "/"))
            || url.as_str().strip_prefix(url.scheme())? != &raw[scheme.len()..]
        {
            return None;
        }
        Some(Self(url.into()))
    }
}

/// `uri` normalised, if it parses and its scheme may be opened.
pub(crate) fn openable(uri: &str) -> Option<String> {
    let url = url::Url::parse(uri).ok()?;
    SCHEMES
        .contains(&url.scheme())
        .then(|| url.as_str().to_owned())
}

/// Byte ranges of the URLs written in `text`.
pub(crate) fn find_urls(text: &str) -> Vec<Range<usize>> {
    if !text.as_bytes().contains(&b':') {
        return Vec::new();
    }
    // ASCII lowercasing keeps every byte offset.
    let lower = text.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut from = 0;
    // Scan the line once. Searching the entire remaining suffix for every
    // absent scheme would make a line with many short links quadratic.
    for (start, _) in lower.char_indices() {
        if start < from {
            continue;
        }
        let Some(prefix) = PREFIXES.iter().find(|p| lower[start..].starts_with(**p)) else {
            continue;
        };
        let body = start + prefix.len();
        let end = trim(
            text,
            start,
            text[body..].find(stops).map_or(text.len(), |i| body + i),
        );
        let word_start = !text[..start]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric());
        let valid_body = if *prefix == "mailto:" {
            end > body
        } else {
            end > body && !text[body..end].starts_with('/')
        };
        if word_start && valid_body {
            found.push(start..end);
        }
        from = end.max(body);
    }
    found
}

/// Characters that end a URL in text: spacing, quotes and angle brackets that commonly
/// enclose one, CJK/full-width punctuation and brackets, ellipsis truncation, and box
/// drawing that frames one in a TUI.
fn stops(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(
            c,
            '<' | '>'
                | '"'
                | '\''
                | '`'
                | '…'
                | '、'
                | '。'
                | '〈'
                | '〉'
                | '《'
                | '》'
                | '「'
                | '」'
                | '『'
                | '』'
                | '【'
                | '】'
                | '〔'
                | '〕'
                | '！'
                | '＂'
                | '＇'
                | '（'
                | '）'
                | '，'
                | '．'
                | '：'
                | '；'
                | '＜'
                | '＞'
                | '？'
                | '［'
                | '］'
                | '｛'
                | '｝'
                | '⟨'
                | '⟩'
        )
        || ('\u{2500}'..='\u{259f}').contains(&c)
}

/// The end of `text[start..end]` without sentence punctuation or an unmatched closing
/// bracket after it, so `(see https://a.example/x_(y)).` keeps only the URL.
fn trim(text: &str, start: usize, mut end: usize) -> usize {
    // Only count when the token actually ends in a closing bracket. Each
    // kind needs at most one count, however many brackets follow the link.
    let mut excess = [None; 3];
    while let Some(&c) = text.as_bytes()[start..end].last() {
        let (i, open) = match c {
            b')' => (0, b'('),
            b']' => (1, b'['),
            b'}' => (2, b'{'),
            b'.' | b',' | b';' | b':' | b'!' | b'?' => {
                end -= 1;
                continue;
            }
            _ => break,
        };
        let count = excess[i].get_or_insert_with(|| {
            text.as_bytes()[start..end].iter().fold(0isize, |n, &b| {
                n + isize::from(b == c) - isize::from(b == open)
            })
        });
        if *count <= 0 {
            break;
        }
        *count -= 1;
        end -= 1;
    }
    end
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::Renderer;
    use ghostty_vt::{Terminal, TerminalOptions};

    const FILES: LinkOptions = LinkOptions {
        files: true,
        apps: false,
    };

    fn frame(cols: u16, rows: u16, output: &str) -> Frame {
        let mut terminal = Terminal::new(TerminalOptions {
            cols,
            rows,
            max_scrollback: 0,
        })
        .unwrap();
        terminal.vt_write(output.as_bytes());
        Renderer::new().unwrap().frame(&terminal).unwrap()
    }

    fn uri_at(frame: &Frame, row: usize, col: usize) -> Option<String> {
        frame
            .link_at(row * frame.cols as usize + col)
            .map(|l| l.target.as_str().to_owned())
    }

    #[test]
    fn text_urls_end_before_trailing_punctuation_and_unmatched_brackets() {
        let f = frame(
            80,
            3,
            "see (https://en.example.org/wiki/A_(b)). Then\r\n\
             [doc](http://a.example/x?y=1&z=2), \"ftp://f.example/p\"\r\n\
             xhttps://no.example mailto:me@example.org!",
        );
        let wiki = Some("https://en.example.org/wiki/A_(b)".to_owned());
        assert_eq!(uri_at(&f, 0, 5), wiki);
        assert_eq!(uri_at(&f, 0, 37), wiki, "last character of the URL");
        assert_eq!(uri_at(&f, 0, 38), None, "the closing bracket after it");
        assert_eq!(uri_at(&f, 0, 3), None);
        assert_eq!(uri_at(&f, 1, 6), Some("http://a.example/x?y=1&z=2".into()));
        assert_eq!(uri_at(&f, 1, 33), None, "the comma after it");
        assert_eq!(uri_at(&f, 1, 37), Some("ftp://f.example/p".into()));
        assert_eq!(uri_at(&f, 2, 3), None, "a scheme inside a word");
        assert_eq!(uri_at(&f, 2, 25), Some("mailto:me@example.org".into()));
    }

    #[test]
    fn a_text_url_continues_across_soft_wrapped_rows_only() {
        let f = frame(10, 6, "go https://a.example/long\r\nhttps://b.example/");
        let link = f.link_at(10 + 4).expect("link on the wrapped row");
        assert_eq!(link.target.as_str(), "https://a.example/long");
        assert_eq!((link.start, link.end), (3, 2 * 10 + 4));
        let link = f.link_at(3 * 10).expect("the next line's own URL");
        assert_eq!(link.target.as_str(), "https://b.example/");
        assert_eq!((link.start, link.end), (3 * 10, 4 * 10 + 7));
    }

    #[test]
    fn hyperlinks_cover_their_cells_and_only_open_web_schemes() {
        let f = frame(
            40,
            2,
            "a \x1b]8;;https://h.example/x\x1b\\here\x1b]8;;\x1b\\ b\r\n\
             \x1b]8;;file:///etc/passwd\x1b\\file\x1b]8;;\x1b\\",
        );
        let link = f.link_at(3).expect("hyperlink");
        assert_eq!(link.target.as_str(), "https://h.example/x");
        assert_eq!((link.start, link.end), (2, 5));
        assert_eq!(f.link_at(6), None);
        assert_eq!(uri_at(&f, 1, 1), None);
    }

    #[test]
    fn text_urls_handle_cjk_prefixes_brackets_punctuation_and_ellipsis() {
        let line = "返信を開く：https://example.com/chat?a=1&b=2 （https://a.example/p） \
                    「https://b.example/x」、【https://c.example/y（詳細）】。 \
                    詳細https://d.example/no-colon https://e.example/trunc… \
                    https://ja.wikipedia.org/wiki/日本語 https:///empty-host";
        let found: Vec<&str> = find_urls(line).into_iter().map(|r| &line[r]).collect();
        assert_eq!(
            found,
            [
                "https://example.com/chat?a=1&b=2",
                "https://a.example/p",
                "https://b.example/x",
                "https://c.example/y",
                "https://d.example/no-colon",
                "https://e.example/trunc",
                "https://ja.wikipedia.org/wiki/日本語",
            ]
        );
    }

    #[test]
    fn app_links_are_opt_in_and_keep_the_actual_target() {
        let options = LinkOptions {
            files: true,
            apps: true,
        };
        let printed = frame(12, 4, "(ssh://demo@example.invalid:22).");
        assert!(printed.link_at(2).is_none());
        let link = printed.link_at_with(21, options).unwrap();
        assert_eq!(link.target.as_str(), "ssh://demo@example.invalid:22");
        assert!(matches!(link.target, Target::App(_)));
        assert_eq!(printed.link_at_with(1, options), Some(link));
        let label = frame(
            50,
            1,
            "\x1b]8;;demo+app://open/a%20b\x1b\\https://example.org\x1b]8;;\x1b\\",
        );
        assert!(label.link_at(2).is_none());
        assert_eq!(
            label.link_at_with(2, options).unwrap().target.as_str(),
            "demo+app://open/a%20b"
        );
        for direct in [
            "https://example.org",
            "mailto:user@example.org",
            "ftp://host",
        ] {
            let f = frame(40, 1, direct);
            assert_eq!(f.link_at_with(1, options), f.link_at(1));
        }
        let file = frame(40, 1, "file:///tmp/report.html");
        assert!(matches!(
            file.link_at_with(3, options).unwrap().target,
            Target::LocalPath(_)
        ));
        assert!(
            file.link_at_with(
                3,
                LinkOptions {
                    files: false,
                    apps: true
                }
            )
            .is_none()
        );
    }

    #[test]
    fn app_links_never_reclassify_files_or_ambiguous_destinations() {
        for raw in [
            "file:///tmp/report",
            "FILE://host/tmp/report",
            "https://example.org",
            "mailto://user@example.org",
            "data://host",
            "JaVaScRiPt://host",
            "command://run",
            "ssh:host",
            "ssh:///path",
            "ssh://host/command",
            "ssh://host?command",
            "ssh://user;arg@host",
            "ssh://-v",
            "ssh://-o@host",
            "ssh://u:pw@host",
            "ssh://user%40other@host",
            "ssh://%2dhost",
            "demo://host/a/../x",
            "demo://host/\\file",
            "demo://host/\n",
            "demo://host/%00",
            "demo://host/%0D%0A",
            "demo://host/%ZZ",
            "demo://host/%E2%80%AE",
            "demo://host/bad space",
            "demo://host/文",
            "rex://session?host=local&session=s1",
            "REX://session?host=local&session=s1",
            "rex://pair?code=x",
        ] {
            assert!(AppUri::parse(raw).is_none(), "{raw}");
        }
        let mixed = frame(
            40,
            1,
            "ssh://exam\x1b]8;;file:///tmp/a\x1b\\ple\x1b]8;;\x1b\\.invalid",
        );
        assert!(
            mixed
                .link_at_with(
                    1,
                    LinkOptions {
                        files: true,
                        apps: true
                    }
                )
                .is_none()
        );
    }

    #[test]
    fn local_file_hover_bounds_tokens_and_trims_wrapped_brackets() {
        let suffix = ")]}".repeat(900);
        let line = format!("/tmp/a(b){suffix}");
        let f = frame(80, 36, &line);
        assert_eq!(
            f.link_at_with(3, FILES).unwrap().target.as_str(),
            "/tmp/a(b)"
        );
        assert!(f.link_at_with(2000, FILES).is_none());
        assert_eq!(token_range(&suffix, 0), None);
        for (prefix, limit) in [
            ("/tmp/a", recent_paths::PATH_MAX),
            ("file:///tmp/a", FILE_URI_MAX),
        ] {
            let oversized = format!("{prefix}{}", ")".repeat(limit));
            assert_eq!(token_range(&oversized, 1), None);
        }
        let url = "https://example.org/a(b)";
        assert_eq!(find_urls(&format!("{url}{suffix} {url}"))[0], 0..url.len());
        assert_eq!(find_urls(&"https://a ".repeat(1000)).len(), 1000);
    }

    #[test]
    fn local_file_text_is_optional_and_decodes_only_uris() {
        let f = frame(
            12,
            6,
            "(/tmp/文%20file.html).\r\nfile:///tmp/a%20b%2520\r\nhttps://e.test/x",
        );
        assert_eq!(f.link_at(7), None);
        let path = f.link_at_with(7, FILES).unwrap();
        assert_eq!(path.target, Target::LocalPath("/tmp/文%20file.html".into()));
        assert_eq!((path.start, path.end), (1, 19));
        assert_eq!(f.link_at_with(17, FILES), Some(path));
        assert_eq!(f.link_at_with(20, FILES), None);
        assert_eq!(f.link_at(25), None);
        assert_eq!(
            f.link_at_with(25, FILES).unwrap().target,
            Target::LocalPath("/tmp/a b%20".into())
        );
        assert_eq!(f.link_at_with(50, FILES), f.link_at(50));
    }

    #[test]
    fn local_file_quoted_paths_preserve_spaces_and_punctuation() {
        let f = frame(40, 1, "see '/tmp/build report.html' now");
        for i in 5..27 {
            let link = f.link_at_with(i, FILES).unwrap();
            assert_eq!(
                link.target,
                Target::LocalPath("/tmp/build report.html".into())
            );
            assert_eq!((link.start, link.end), (5, 26));
        }
        assert!(f.link_at_with(27, FILES).is_none());
        let unfinished = frame(40, 1, "see '/tmp/build report");
        assert!(unfinished.link_at_with(6, FILES).is_none());
    }

    #[test]
    fn local_file_does_not_reinterpret_other_links_or_relative_paths() {
        for token in [
            "ssh://host/tmp/report",
            "file://host.invalid/tmp/report",
            "//server/share",
            "../tmp/report",
            "~/tmp/report",
            "/tmp/..",
            "/a/../tmp/report",
            "custom:/tmp/report",
        ] {
            let f = frame(60, 1, token);
            for i in 0..token.len() {
                assert_eq!(f.link_at_with(i, FILES), None, "{token} at {i}");
            }
        }
        let f = frame(
            50,
            1,
            "\x1b]8;;file://host.invalid/tmp/report\x1b\\/tmp\x1b]8;;\x1b\\/report",
        );
        assert_eq!(f.link_at_with(1, FILES), None);
        assert_eq!(f.link_at_with(6, FILES), None);
    }

    #[test]
    fn local_file_uri_requires_an_unambiguous_absolute_path() {
        for uri in ["FILE://localhost/tmp/a", "file:/tmp/a", "file:///tmp/%61"] {
            assert_eq!(file_uri(uri).as_deref(), Some("/tmp/a"));
        }
        for uri in [
            "file:tmp/a",
            "file://user@localhost/tmp/a",
            "file://localhost:20/tmp/a",
            "file:////host/share",
            "file:///tmp/./a",
            "file:///tmp/%2e",
            "file:///tmp/.%2E/a",
            "file:///tmp/%2fa",
            "file:///tmp/%5Ca",
            "file:///tmp/a%20",
            "file:///tmp/a?x",
            "file:///tmp/a#x",
            "file:///tmp/a\\b",
            "file:///tmp/%",
            "file:///tmp/%xy",
            "file:///tmp/%ff",
            "file:///tmp/%00",
            "file:///tmp/%0a",
            "file:///tmp/%E2%80%AEa",
            "file:///tmp/a\tb",
        ] {
            assert_eq!(file_uri(uri), None, "{uri:?}");
        }
    }
}
