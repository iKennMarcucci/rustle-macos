use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Boundary, Direction, Point};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::search::{RegexIter, RegexSearch};

const URL_PATTERN: &str = "(?:https?://|ftp://|file://|mailto:|ssh://|git://|gemini://)[^\u{0000}-\u{001F}\u{007F}-\u{009F}<>\"\\s{}\\^⟨⟩`\\\\]+";
const TRAILING_PUNCTUATION: &[char] = &['.', ',', ':', ';', '!', '?', '\'', '"'];
const MAX_HYPERLINK_CELLS: usize = 4096;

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
