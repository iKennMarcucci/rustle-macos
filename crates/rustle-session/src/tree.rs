use std::fmt::Write as _;

const EPSILON: f32 = 1e-4;
const MAX_LEAVES: usize = 64;
const DEFAULT_RATIO: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PaneKey(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitAxis {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Branch {
    First,
    Second,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PaneNode {
    Leaf(PaneKey),
    Split {
        axis: SplitAxis,
        ratio: f32,
        first: Box<PaneNode>,
        second: Box<PaneNode>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseOutcome {
    Closed { focus: PaneKey },
    Last,
    Missing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PaneTree {
    root: PaneNode,
    next: u32,
}

impl Rect {
    const UNIT: Rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 1.0,
        height: 1.0,
    };

    /// Returns the right edge.
    ///
    /// # Returns
    /// `x + width`.
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    /// Returns the bottom edge.
    ///
    /// # Returns
    /// `y + height`.
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    /// Splits the rectangle in two along an axis.
    ///
    /// # Arguments
    /// * `axis` - `Horizontal` cuts it into left and right parts.
    /// * `ratio` - The share of the first part.
    ///
    /// # Returns
    /// The first and second parts.
    fn split(&self, axis: SplitAxis, ratio: f32) -> (Rect, Rect) {
        match axis {
            SplitAxis::Horizontal => {
                let first = self.width * ratio;
                (
                    Rect {
                        width: first,
                        ..*self
                    },
                    Rect {
                        x: self.x + first,
                        width: self.width - first,
                        ..*self
                    },
                )
            }
            SplitAxis::Vertical => {
                let first = self.height * ratio;
                (
                    Rect {
                        height: first,
                        ..*self
                    },
                    Rect {
                        y: self.y + first,
                        height: self.height - first,
                        ..*self
                    },
                )
            }
        }
    }
}

impl PaneNode {
    /// Collects the leaves in reading order.
    ///
    /// # Arguments
    /// * `out` - Receives the keys.
    fn collect(&self, out: &mut Vec<PaneKey>) {
        match self {
            PaneNode::Leaf(key) => out.push(*key),
            PaneNode::Split { first, second, .. } => {
                first.collect(out);
                second.collect(out);
            }
        }
    }

    /// Collects every leaf with its rectangle inside `area`.
    ///
    /// # Arguments
    /// * `area` - The space this node fills.
    /// * `out` - Receives the keys and rectangles.
    fn layout(&self, area: Rect, out: &mut Vec<(PaneKey, Rect)>) {
        match self {
            PaneNode::Leaf(key) => out.push((*key, area)),
            PaneNode::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let (left, right) = area.split(*axis, *ratio);
                first.layout(left, out);
                second.layout(right, out);
            }
        }
    }

    /// Returns the first leaf in reading order.
    ///
    /// # Returns
    /// The top-left leaf of this subtree.
    fn first_leaf(&self) -> PaneKey {
        match self {
            PaneNode::Leaf(key) => *key,
            PaneNode::Split { first, .. } => first.first_leaf(),
        }
    }

    /// Returns the last leaf in reading order.
    ///
    /// # Returns
    /// The bottom-right leaf of this subtree.
    fn last_leaf(&self) -> PaneKey {
        match self {
            PaneNode::Leaf(key) => *key,
            PaneNode::Split { second, .. } => second.last_leaf(),
        }
    }

    /// Finds the leaf with `key` and replaces it by a split with a new pane after it.
    ///
    /// # Arguments
    /// * `key` - The pane to split.
    /// * `axis` - The split axis.
    /// * `new` - The key of the new pane.
    ///
    /// # Returns
    /// True when the leaf was found.
    fn split(&mut self, key: PaneKey, axis: SplitAxis, new: PaneKey) -> bool {
        match self {
            PaneNode::Leaf(leaf) if *leaf == key => {
                *self = PaneNode::Split {
                    axis,
                    ratio: DEFAULT_RATIO,
                    first: Box::new(PaneNode::Leaf(key)),
                    second: Box::new(PaneNode::Leaf(new)),
                };
                true
            }
            PaneNode::Leaf(_) => false,
            PaneNode::Split { first, second, .. } => {
                first.split(key, axis, new) || second.split(key, axis, new)
            }
        }
    }

    /// Removes the leaf with `key` from below this split node.
    ///
    /// # Arguments
    /// * `key` - The pane to remove; this node itself must not be that leaf.
    ///
    /// # Returns
    /// The pane next to the removed one, or `None` when the key is not below this node.
    fn remove(&mut self, key: PaneKey) -> Option<PaneKey> {
        let PaneNode::Split { first, second, .. } = self else {
            return None;
        };
        if **first == PaneNode::Leaf(key) {
            let focus = second.first_leaf();
            *self = std::mem::replace(second.as_mut(), PaneNode::Leaf(key));
            return Some(focus);
        }
        if **second == PaneNode::Leaf(key) {
            let focus = first.last_leaf();
            *self = std::mem::replace(first.as_mut(), PaneNode::Leaf(key));
            return Some(focus);
        }
        first.remove(key).or_else(|| second.remove(key))
    }

    /// Follows a path of branches down to a node.
    ///
    /// # Arguments
    /// * `path` - The branches to take from this node.
    ///
    /// # Returns
    /// The node at the end of the path, if every step exists.
    fn descend_mut(&mut self, path: &[Branch]) -> Option<&mut PaneNode> {
        let Some((step, rest)) = path.split_first() else {
            return Some(self);
        };
        match self {
            PaneNode::Leaf(_) => None,
            PaneNode::Split { first, second, .. } => match step {
                Branch::First => first.descend_mut(rest),
                Branch::Second => second.descend_mut(rest),
            },
        }
    }

    /// Writes this node in layout text form.
    ///
    /// # Arguments
    /// * `out` - Receives the text.
    fn write(&self, out: &mut String) {
        match self {
            PaneNode::Leaf(key) => {
                let _ = write!(out, "{}", key.0);
            }
            PaneNode::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let tag = match axis {
                    SplitAxis::Horizontal => 'h',
                    SplitAxis::Vertical => 'v',
                };
                let _ = write!(out, "{tag}({ratio:.4},");
                first.write(out);
                out.push(',');
                second.write(out);
                out.push(')');
            }
        }
    }
}

impl Default for PaneTree {
    fn default() -> Self {
        Self::new()
    }
}

impl PaneTree {
    /// Creates a tree with one pane.
    ///
    /// # Returns
    /// A tree whose only pane is `PaneKey(1)`.
    pub fn new() -> Self {
        Self {
            root: PaneNode::Leaf(PaneKey(1)),
            next: 2,
        }
    }

    /// Returns the root node for rendering.
    ///
    /// # Returns
    /// The root.
    pub fn root(&self) -> &PaneNode {
        &self.root
    }

    /// Lists the panes in reading order.
    ///
    /// # Returns
    /// Every pane key, top-left first.
    pub fn leaves(&self) -> Vec<PaneKey> {
        let mut out = Vec::new();
        self.root.collect(&mut out);
        out
    }

    /// Returns the number of panes.
    ///
    /// # Returns
    /// At least 1.
    pub fn pane_count(&self) -> usize {
        self.leaves().len()
    }

    /// Tells whether the tree has a single pane.
    ///
    /// # Returns
    /// True for one pane.
    pub fn is_single(&self) -> bool {
        matches!(self.root, PaneNode::Leaf(_))
    }

    /// Tells whether a pane is in the tree.
    ///
    /// # Arguments
    /// * `key` - The pane.
    ///
    /// # Returns
    /// True when present.
    pub fn contains(&self, key: PaneKey) -> bool {
        self.leaves().contains(&key)
    }

    /// Splits a pane and places a new pane right of it or below it.
    ///
    /// # Arguments
    /// * `target` - The pane to split.
    /// * `axis` - `Horizontal` puts the new pane on the right, `Vertical` below.
    ///
    /// # Returns
    /// The new pane, or `None` when `target` is missing or the tree is full.
    pub fn split(&mut self, target: PaneKey, axis: SplitAxis) -> Option<PaneKey> {
        if self.pane_count() >= MAX_LEAVES {
            return None;
        }
        let new = PaneKey(self.next);
        if !self.root.split(target, axis, new) {
            return None;
        }
        self.next += 1;
        Some(new)
    }

    /// Closes a pane; its sibling takes the freed space.
    ///
    /// # Arguments
    /// * `target` - The pane to close.
    ///
    /// # Returns
    /// The pane to focus next, `Last` when it is the only pane (the tree is unchanged), or `Missing`.
    pub fn close(&mut self, target: PaneKey) -> CloseOutcome {
        if self.root == PaneNode::Leaf(target) {
            return CloseOutcome::Last;
        }
        match self.root.remove(target) {
            Some(focus) => CloseOutcome::Closed { focus },
            None => CloseOutcome::Missing,
        }
    }

    /// Lays the panes out in the unit square.
    ///
    /// # Returns
    /// Every pane with its rectangle, in reading order.
    pub fn rects(&self) -> Vec<(PaneKey, Rect)> {
        let mut out = Vec::new();
        self.root.layout(Rect::UNIT, &mut out);
        out
    }

    /// Finds the pane next to another one in a direction.
    ///
    /// # Arguments
    /// * `from` - The pane to start from.
    /// * `direction` - Where to look.
    ///
    /// # Returns
    /// The nearest pane that touches `from` on that side, preferring the larger shared edge.
    pub fn neighbor(&self, from: PaneKey, direction: Direction) -> Option<PaneKey> {
        let rects = self.rects();
        let (_, origin) = rects.iter().find(|(key, _)| *key == from)?;
        rects
            .iter()
            .filter(|(key, _)| *key != from)
            .filter_map(|(key, rect)| {
                let (gap, overlap, offset) = relation(origin, rect, direction)?;
                Some((*key, gap, overlap, offset))
            })
            .min_by(|a, b| {
                a.1.total_cmp(&b.1)
                    .then(b.2.total_cmp(&a.2))
                    .then(a.3.total_cmp(&b.3))
            })
            .map(|(key, ..)| key)
    }

    /// Moves the divider of the split at `path`.
    ///
    /// # Arguments
    /// * `path` - The branches from the root to the split.
    /// * `ratio` - The share of the first side.
    /// * `min` - The smallest share either side may keep, from 0 to 0.5.
    ///
    /// # Returns
    /// True when `path` names a split.
    pub fn set_ratio(&mut self, path: &[Branch], ratio: f32, min: f32) -> bool {
        let Some(PaneNode::Split { ratio: current, .. }) = self.root.descend_mut(path) else {
            return false;
        };
        let min = min.clamp(0.0, 0.5);
        *current = if ratio.is_finite() {
            ratio.clamp(min, 1.0 - min)
        } else {
            DEFAULT_RATIO
        };
        true
    }

    /// Writes the tree in its stored text form, such as `h(0.5000,1,v(0.4200,2,3))`.
    ///
    /// # Returns
    /// The layout text.
    pub fn to_layout(&self) -> String {
        let mut out = String::new();
        self.root.write(&mut out);
        out
    }

    /// Reads a tree from its stored text form.
    ///
    /// # Arguments
    /// * `text` - The layout text.
    ///
    /// # Returns
    /// The tree, or `None` when the text is malformed, repeats a key or exceeds 64 panes.
    pub fn from_layout(text: &str) -> Option<Self> {
        let mut parser = LayoutParser {
            bytes: text.as_bytes(),
            position: 0,
            keys: Vec::new(),
        };
        let root = parser.node(0)?;
        if parser.position != parser.bytes.len() {
            return None;
        }
        let next = parser.keys.iter().map(|key| key.0).max()?.checked_add(1)?;
        Some(Self { root, next })
    }
}

/// Measures how a candidate pane sits relative to an origin pane in a direction.
///
/// # Arguments
/// * `origin` - The starting pane.
/// * `candidate` - The other pane.
/// * `direction` - Where to look.
///
/// # Returns
/// Gap between the facing edges, length of the shared edge and center offset, or `None` when the candidate is not on that side.
fn relation(origin: &Rect, candidate: &Rect, direction: Direction) -> Option<(f32, f32, f32)> {
    let (gap, start, end, other_start, other_end) = match direction {
        Direction::Right => (
            candidate.x - origin.right(),
            origin.y,
            origin.bottom(),
            candidate.y,
            candidate.bottom(),
        ),
        Direction::Left => (
            origin.x - candidate.right(),
            origin.y,
            origin.bottom(),
            candidate.y,
            candidate.bottom(),
        ),
        Direction::Down => (
            candidate.y - origin.bottom(),
            origin.x,
            origin.right(),
            candidate.x,
            candidate.right(),
        ),
        Direction::Up => (
            origin.y - candidate.bottom(),
            origin.x,
            origin.right(),
            candidate.x,
            candidate.right(),
        ),
    };
    let overlap = end.min(other_end) - start.max(other_start);
    if gap < -EPSILON || overlap <= EPSILON {
        return None;
    }
    let offset = ((start + end) - (other_start + other_end)).abs() / 2.0;
    Some((gap.max(0.0), overlap, offset))
}

struct LayoutParser<'a> {
    bytes: &'a [u8],
    position: usize,
    keys: Vec<PaneKey>,
}

impl LayoutParser<'_> {
    /// Parses one node.
    ///
    /// # Arguments
    /// * `depth` - The nesting depth, bounded to protect the stack.
    ///
    /// # Returns
    /// The node, or `None` on malformed text.
    fn node(&mut self, depth: usize) -> Option<PaneNode> {
        if depth > MAX_LEAVES {
            return None;
        }
        let axis = match self.bytes.get(self.position)? {
            b'h' => SplitAxis::Horizontal,
            b'v' => SplitAxis::Vertical,
            _ => return self.leaf(),
        };
        self.position += 1;
        self.expect(b'(')?;
        let ratio = self.number()?;
        if !(ratio > 0.0 && ratio < 1.0) {
            return None;
        }
        self.expect(b',')?;
        let first = self.node(depth + 1)?;
        self.expect(b',')?;
        let second = self.node(depth + 1)?;
        self.expect(b')')?;
        Some(PaneNode::Split {
            axis,
            ratio,
            first: Box::new(first),
            second: Box::new(second),
        })
    }

    /// Parses a pane key.
    ///
    /// # Returns
    /// The leaf, or `None` for a missing, zero or repeated key, or too many panes.
    fn leaf(&mut self) -> Option<PaneNode> {
        let start = self.position;
        while self
            .bytes
            .get(self.position)
            .is_some_and(u8::is_ascii_digit)
        {
            self.position += 1;
        }
        let digits = std::str::from_utf8(&self.bytes[start..self.position]).ok()?;
        let key = PaneKey(digits.parse::<u32>().ok().filter(|value| *value > 0)?);
        if self.keys.contains(&key) || self.keys.len() >= MAX_LEAVES {
            return None;
        }
        self.keys.push(key);
        Some(PaneNode::Leaf(key))
    }

    /// Parses a decimal ratio.
    ///
    /// # Returns
    /// The number, or `None` when no number is there.
    fn number(&mut self) -> Option<f32> {
        let start = self.position;
        while self
            .bytes
            .get(self.position)
            .is_some_and(|byte| byte.is_ascii_digit() || *byte == b'.')
        {
            self.position += 1;
        }
        std::str::from_utf8(&self.bytes[start..self.position])
            .ok()?
            .parse()
            .ok()
    }

    /// Consumes one expected byte.
    ///
    /// # Arguments
    /// * `byte` - The byte that must come next.
    ///
    /// # Returns
    /// `Some(())` when it was there.
    fn expect(&mut self, byte: u8) -> Option<()> {
        (self.bytes.get(self.position) == Some(&byte)).then(|| self.position += 1)
    }
}
