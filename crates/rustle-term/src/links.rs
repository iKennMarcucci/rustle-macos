use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Boundary, Column, Direction, Line, Point};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::search::{RegexIter, RegexSearch};

const SCHEMES: [&str; 8] = [
    "https://",
    "http://",
    "ftp://",
    "file://",
    "mailto:",
    "ssh://",
    "git://",
    "gemini://",
];
const URL_PATTERN: &str = "(?:https?://|ftp://|file://|mailto:|ssh://|git://|gemini://)[^\u{0000}-\u{001F}\u{007F}-\u{009F}<>\"\\s{}\\^⟨⟩`\\\\]+";
const TRAILING_PUNCTUATION: &[char] = &['.', ',', ':', ';', '!', '?', '\'', '"'];
const MAX_HYPERLINK_CELLS: usize = 4096;
const MAX_SEARCH_LINES: i32 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    Url,
    Hyperlink,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GridLink {
    pub target: String,
    pub kind: LinkKind,
    pub start: Point,
    pub end: Point,
}

#[derive(Default)]
pub(crate) struct LinkFinder {
    regex: Option<RegexSearch>,
}

impl LinkFinder {
    /// Finds the link under a grid point: an OSC 8 hyperlink first, then a URL in the text.
    ///
    /// # Arguments
    /// * `term` - The terminal state.
    /// * `point` - The grid point under the mouse.
    ///
    /// # Returns
    /// The link target and its cell range, or `None`.
    pub fn link_at<T>(&mut self, term: &Term<T>, point: Point) -> Option<GridLink> {
        hyperlink_at(term, point).or_else(|| self.url_at(term, point))
    }

    /// Finds the cells of every link shown in the viewport, for underlining.
    ///
    /// # Arguments
    /// * `term` - The terminal state.
    ///
    /// # Returns
    /// Inclusive grid ranges in reading order, overlaps merged.
    pub fn visible_links<T>(&mut self, term: &Term<T>) -> Vec<(Point, Point)> {
        let top = Line(-i32::try_from(term.grid().display_offset()).unwrap_or(i32::MAX));
        let bottom = top + i32::try_from(term.screen_lines()).unwrap_or(i32::MAX) - 1;
        self.links_between(term, top, bottom)
    }

    /// Finds the cells of every link on some grid lines, for underlining.
    ///
    /// # Arguments
    /// * `term` - The terminal state.
    /// * `top` - First line.
    /// * `bottom` - Last line.
    ///
    /// # Returns
    /// Inclusive grid ranges in reading order, overlaps merged.
    pub fn links_between<T>(
        &mut self,
        term: &Term<T>,
        top: Line,
        bottom: Line,
    ) -> Vec<(Point, Point)> {
        if bottom < top {
            return Vec::new();
        }
        let mut ranges = self.visible_urls(term, top, bottom);
        ranges.extend(visible_hyperlinks(term, top, bottom));
        merge_ranges(ranges)
    }

    /// Finds the URLs whose text reaches into the viewport.
    ///
    /// # Arguments
    /// * `term` - The terminal state.
    /// * `top` - First visible line.
    /// * `bottom` - Last visible line.
    ///
    /// # Returns
    /// The URL ranges, trailing punctuation excluded.
    fn visible_urls<T>(&mut self, term: &Term<T>, top: Line, bottom: Line) -> Vec<(Point, Point)> {
        if self.regex.is_none() {
            self.regex = RegexSearch::new(URL_PATTERN).ok();
        }
        let Some(regex) = self.regex.as_mut() else {
            return Vec::new();
        };
        let mut start = term.line_search_left(Point::new(top, Column(0)));
        let mut end = term.line_search_right(Point::new(bottom, term.last_column()));
        start.line = start.line.max(top - MAX_SEARCH_LINES);
        end.line = end.line.min(bottom + MAX_SEARCH_LINES);
        RegexIter::new(start, end, Direction::Right, term, regex)
            .skip_while(|found| found.end().line < top)
            .take_while(|found| found.start().line <= bottom)
            .map(|found| {
                let (start, end) = (*found.start(), *found.end());
                let text = term.bounds_to_string(start, end);
                let trimmed = text.chars().count() - trim_url(&text).chars().count();
                (start, end.sub(term, Boundary::Grid, trimmed))
            })
            .collect()
    }

    /// Finds a URL written in the logical line under a point.
    ///
    /// # Arguments
    /// * `term` - The terminal state.
    /// * `point` - The grid point under the mouse.
    ///
    /// # Returns
    /// The URL and its cell range, or `None`.
    fn url_at<T>(&mut self, term: &Term<T>, point: Point) -> Option<GridLink> {
        if self.regex.is_none() {
            self.regex = RegexSearch::new(URL_PATTERN).ok();
        }
        let regex = self.regex.as_mut()?;
        let start = term.line_search_left(point);
        let end = term.line_search_right(point);
        let found = RegexIter::new(start, end, Direction::Right, term, regex)
            .take_while(|found| *found.start() <= point)
            .find(|found| point <= *found.end())?;
        let (start, end) = (*found.start(), *found.end());
        let text = term.bounds_to_string(start, end);
        let target = trim_url(&text);
        let trimmed = text.chars().count() - target.chars().count();
        let end = end.sub(term, Boundary::Grid, trimmed);
        (point <= end).then(|| GridLink {
            target: target.to_string(),
            kind: LinkKind::Url,
            start,
            end,
        })
    }
}

/// Finds the URLs written in a text.
///
/// # Arguments
/// * `text` - The text.
///
/// # Returns
/// Each URL with its character range, trailing punctuation excluded.
pub(crate) fn text_urls(text: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let mut found = Vec::new();
    let mut characters = text.char_indices().enumerate().peekable();
    while let Some((index, (byte, _))) = characters.next() {
        let rest = &text[byte..];
        let Some(scheme) = SCHEMES.iter().find(|scheme| rest.starts_with(**scheme)) else {
            continue;
        };
        let end = rest
            .char_indices()
            .skip(scheme.chars().count())
            .find(|(_, character)| !url_char(*character))
            .map_or(rest.len(), |(offset, _)| offset);
        let url = trim_url(&rest[..end]);
        if url.len() <= scheme.len() {
            continue;
        }
        let length = url.chars().count();
        found.push((index..index + length, url));
        while characters
            .peek()
            .is_some_and(|(next, _)| *next < index + length)
        {
            characters.next();
        }
    }
    found
}

/// Tells whether a character may appear in a URL after its scheme.
///
/// # Arguments
/// * `character` - The character.
///
/// # Returns
/// False for controls, whitespace, quotes, angle and curly brackets, carets, backticks and backslashes.
fn url_char(character: char) -> bool {
    !(character.is_control()
        || character.is_whitespace()
        || matches!(
            character,
            '<' | '>' | '"' | '{' | '}' | '^' | '⟨' | '⟩' | '`' | '\\'
        ))
}

/// Removes trailing punctuation and unbalanced closing brackets from a URL match.
///
/// # Arguments
/// * `url` - The raw match.
///
/// # Returns
/// The URL as the user most likely meant it.
pub(crate) fn trim_url(url: &str) -> &str {
    let mut trimmed = url;
    loop {
        let before = trimmed.len();
        trimmed = trimmed.trim_end_matches(TRAILING_PUNCTUATION);
        for (open, close) in [('(', ')'), ('[', ']')] {
            if trimmed.ends_with(close)
                && trimmed.matches(open).count() < trimmed.matches(close).count()
            {
                trimmed = &trimmed[..trimmed.len() - close.len_utf8()];
            }
        }
        if trimmed.len() == before {
            return trimmed;
        }
    }
}

/// Finds the runs of visible cells that carry the same OSC 8 hyperlink.
///
/// # Arguments
/// * `term` - The terminal state.
/// * `top` - First visible line.
/// * `bottom` - Last visible line.
///
/// # Returns
/// One range per run, in reading order.
fn visible_hyperlinks<T>(term: &Term<T>, top: Line, bottom: Line) -> Vec<(Point, Point)> {
    let grid = term.grid();
    let mut ranges = Vec::new();
    let mut open: Option<(alacritty_terminal::term::cell::Hyperlink, Point, Point)> = None;
    for line in top.0..=bottom.0 {
        for column in 0..term.columns() {
            let point = Point::new(Line(line), Column(column));
            let link = grid[point].hyperlink();
            match (&mut open, link) {
                (Some((current, _, end)), Some(link)) if *current == link => *end = point,
                (_, link) => {
                    if let Some((_, start, end)) = open.take() {
                        ranges.push((start, end));
                    }
                    open = link.map(|link| (link, point, point));
                }
            }
        }
    }
    ranges.extend(open.map(|(_, start, end)| (start, end)));
    ranges
}

/// Sorts ranges and joins the ones that overlap or touch.
///
/// # Arguments
/// * `ranges` - Inclusive grid ranges.
///
/// # Returns
/// Disjoint ranges in reading order.
fn merge_ranges(mut ranges: Vec<(Point, Point)>) -> Vec<(Point, Point)> {
    ranges.sort_by_key(|range| range.0);
    let mut merged: Vec<(Point, Point)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// Finds the OSC 8 hyperlink under a point and the cells it spans.
///
/// # Arguments
/// * `term` - The terminal state.
/// * `point` - The grid point under the mouse.
///
/// # Returns
/// The hyperlink URI and range, or `None`.
fn hyperlink_at<T>(term: &Term<T>, point: Point) -> Option<GridLink> {
    let grid = term.grid();
    let link = grid[point].hyperlink()?;
    let first = Point::new(term.topmost_line(), alacritty_terminal::index::Column(0));
    let last = Point::new(term.bottommost_line(), term.last_column());
    let mut start = point;
    for _ in 0..MAX_HYPERLINK_CELLS {
        if start == first {
            break;
        }
        let previous = start.sub(term, Boundary::Grid, 1);
        if grid[previous].hyperlink().as_ref() != Some(&link) {
            break;
        }
        start = previous;
    }
    let mut end = point;
    for _ in 0..MAX_HYPERLINK_CELLS {
        if end == last {
            break;
        }
        let next = end.add(term, Boundary::Grid, 1);
        if grid[next].hyperlink().as_ref() != Some(&link) {
            break;
        }
        end = next;
    }
    Some(GridLink {
        target: link.uri().to_string(),
        kind: LinkKind::Hyperlink,
        start,
        end,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_sentence_punctuation_and_unbalanced_brackets() {
        assert_eq!(trim_url("https://a.io/x."), "https://a.io/x");
        assert_eq!(trim_url("https://a.io/x),"), "https://a.io/x");
        assert_eq!(
            trim_url("https://en.wikipedia.org/wiki/Rust_(lenguaje)"),
            "https://en.wikipedia.org/wiki/Rust_(lenguaje)"
        );
        assert_eq!(trim_url("https://a.io/q?x=1&y=2"), "https://a.io/q?x=1&y=2");
    }
}
