use gpui::{
    BorderStyle, Bounds, Corners, Edges, Hsla, Pixels, Window, point, px, quad, size,
    transparent_black,
};

const LIGHT_DIVISOR: f32 = 8.0;
const SHADES: [f32; 3] = [0.25, 0.5, 0.75];
const EIGHTHS: f32 = 8.0;
const UPPER_LEFT: u8 = 1;
const UPPER_RIGHT: u8 = 2;
const LOWER_LEFT: u8 = 4;
const LOWER_RIGHT: u8 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Weight {
    None,
    Light,
    Heavy,
    Double,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Arms {
    up: Weight,
    right: Weight,
    down: Weight,
    left: Weight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomRight,
    BottomLeft,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Piece {
    Rect {
        bounds: Bounds<Pixels>,
        alpha: f32,
    },
    Arc {
        bounds: Bounds<Pixels>,
        corner: Corner,
        thickness: Pixels,
        radius: Pixels,
    },
}

#[derive(Debug, Clone, Copy)]
struct Cell {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    scale: f32,
    light: f32,
}

impl Cell {
    /// Captures a cell's geometry and its light line thickness in device pixels.
    ///
    /// # Arguments
    /// * `bounds` - The cell bounds.
    /// * `scale` - Device pixels per logical pixel.
    ///
    /// # Returns
    /// The cell geometry.
    fn new(bounds: Bounds<Pixels>, scale: f32) -> Self {
        let width = f32::from(bounds.size.width);
        let light = ((width / LIGHT_DIVISOR) * scale).round().max(1.0) / scale;
        Self {
            left: f32::from(bounds.origin.x),
            top: f32::from(bounds.origin.y),
            width,
            height: f32::from(bounds.size.height),
            scale,
            light,
        }
    }

    /// Rounds a coordinate to the device pixel grid.
    ///
    /// # Arguments
    /// * `value` - Logical coordinate.
    ///
    /// # Returns
    /// The snapped coordinate.
    fn snap(&self, value: f32) -> f32 {
        (value * self.scale).round() / self.scale
    }

    /// Gives the right edge of the cell.
    ///
    /// # Returns
    /// The x coordinate.
    fn right(&self) -> f32 {
        self.left + self.width
    }

    /// Gives the bottom edge of the cell.
    ///
    /// # Returns
    /// The y coordinate.
    fn bottom(&self) -> f32 {
        self.top + self.height
    }

    /// Finds where a centered vertical band of some width starts.
    ///
    /// # Arguments
    /// * `extent` - The band width.
    ///
    /// # Returns
    /// The band's left edge.
    fn band_x(&self, extent: f32) -> f32 {
        self.snap(self.left + (self.width - extent) / 2.0)
    }

    /// Finds where a centered horizontal band of some height starts.
    ///
    /// # Arguments
    /// * `extent` - The band height.
    ///
    /// # Returns
    /// The band's top edge.
    fn band_y(&self, extent: f32) -> f32 {
        self.snap(self.top + (self.height - extent) / 2.0)
    }

    /// Gives the stroke width of a line weight.
    ///
    /// # Arguments
    /// * `weight` - The line weight.
    ///
    /// # Returns
    /// The stroke width, zero for no line.
    fn thickness(&self, weight: Weight) -> f32 {
        match weight {
            Weight::None => 0.0,
            Weight::Light | Weight::Double => self.light,
            Weight::Heavy => self.light * 2.0,
        }
    }

    /// Builds an opaque rectangle piece from its edges.
    ///
    /// # Arguments
    /// * `left`, `top`, `right`, `bottom` - The edges.
    ///
    /// # Returns
    /// The piece.
    fn rect(&self, left: f32, top: f32, right: f32, bottom: f32) -> Piece {
        self.shade(left, top, right, bottom, 1.0)
    }

    /// Builds a translucent rectangle piece from its edges.
    ///
    /// # Arguments
    /// * `left`, `top`, `right`, `bottom` - The edges.
    /// * `alpha` - Opacity relative to the glyph color.
    ///
    /// # Returns
    /// The piece.
    fn shade(&self, left: f32, top: f32, right: f32, bottom: f32, alpha: f32) -> Piece {
        Piece::Rect {
            bounds: Bounds::new(
                point(px(left), px(top)),
                size(px((right - left).max(0.0)), px((bottom - top).max(0.0))),
            ),
            alpha,
        }
    }
}

/// Decodes a line weight digit of the arm tables.
///
/// # Arguments
/// * `digit` - 0 none, 1 light, 2 heavy, 3 double.
///
/// # Returns
/// The weight.
fn weight(digit: u8) -> Weight {
    match digit {
        1 => Weight::Light,
        2 => Weight::Heavy,
        3 => Weight::Double,
        _ => Weight::None,
    }
}

/// Builds arms from up, right, down and left weight digits.
///
/// # Arguments
/// * `digits` - Weights clockwise from up.
///
/// # Returns
/// The arms.
fn arms(digits: [u8; 4]) -> Arms {
    Arms {
        up: weight(digits[0]),
        right: weight(digits[1]),
        down: weight(digits[2]),
        left: weight(digits[3]),
    }
}

const SOLID_LINES: [[u8; 4]; 76] = [
    [0, 1, 0, 1],
    [0, 2, 0, 2],
    [1, 0, 1, 0],
    [2, 0, 2, 0],
    [0, 1, 0, 1],
    [0, 2, 0, 2],
    [1, 0, 1, 0],
    [2, 0, 2, 0],
    [0, 1, 0, 1],
    [0, 2, 0, 2],
    [1, 0, 1, 0],
    [2, 0, 2, 0],
    [0, 1, 1, 0],
    [0, 2, 1, 0],
    [0, 1, 2, 0],
    [0, 2, 2, 0],
    [0, 0, 1, 1],
    [0, 0, 1, 2],
    [0, 0, 2, 1],
    [0, 0, 2, 2],
    [1, 1, 0, 0],
    [1, 2, 0, 0],
    [2, 1, 0, 0],
    [2, 2, 0, 0],
    [1, 0, 0, 1],
    [1, 0, 0, 2],
    [2, 0, 0, 1],
    [2, 0, 0, 2],
    [1, 1, 1, 0],
    [1, 2, 1, 0],
    [2, 1, 1, 0],
    [1, 1, 2, 0],
    [2, 1, 2, 0],
    [2, 2, 1, 0],
    [1, 2, 2, 0],
    [2, 2, 2, 0],
    [1, 0, 1, 1],
    [1, 0, 1, 2],
    [2, 0, 1, 1],
    [1, 0, 2, 1],
    [2, 0, 2, 1],
    [2, 0, 1, 2],
    [1, 0, 2, 2],
    [2, 0, 2, 2],
    [0, 1, 1, 1],
    [0, 1, 1, 2],
    [0, 2, 1, 1],
    [0, 2, 1, 2],
    [0, 1, 2, 1],
    [0, 1, 2, 2],
    [0, 2, 2, 1],
    [0, 2, 2, 2],
    [1, 1, 0, 1],
    [1, 1, 0, 2],
    [1, 2, 0, 1],
    [1, 2, 0, 2],
    [2, 1, 0, 1],
    [2, 1, 0, 2],
    [2, 2, 0, 1],
    [2, 2, 0, 2],
    [1, 1, 1, 1],
    [1, 1, 1, 2],
    [1, 2, 1, 1],
    [1, 2, 1, 2],
    [2, 1, 1, 1],
    [1, 1, 2, 1],
    [2, 1, 2, 1],
    [2, 1, 1, 2],
    [2, 2, 1, 1],
    [1, 1, 2, 2],
    [1, 2, 2, 1],
    [2, 2, 1, 2],
    [1, 2, 2, 2],
    [2, 1, 2, 2],
    [2, 2, 2, 1],
    [2, 2, 2, 2],
];

const DOUBLE_LINES: [(char, [u8; 4]); 11] = [
    ('═', [0, 3, 0, 3]),
    ('║', [3, 0, 3, 0]),
    ('╔', [0, 3, 3, 0]),
    ('╗', [0, 0, 3, 3]),
    ('╚', [3, 3, 0, 0]),
    ('╝', [3, 0, 0, 3]),
    ('╠', [3, 3, 3, 0]),
    ('╣', [3, 0, 3, 3]),
    ('╦', [0, 3, 3, 3]),
    ('╩', [3, 3, 0, 3]),
    ('╬', [3, 3, 3, 3]),
];

const HALF_LINES: [[u8; 4]; 12] = [
    [0, 0, 0, 1],
    [1, 0, 0, 0],
    [0, 1, 0, 0],
    [0, 0, 1, 0],
    [0, 0, 0, 2],
    [2, 0, 0, 0],
    [0, 2, 0, 0],
    [0, 0, 2, 0],
    [0, 2, 0, 1],
    [1, 0, 2, 0],
    [0, 1, 0, 2],
    [2, 0, 1, 0],
];

/// Finds the dash count of a dashed box-drawing line.
///
/// # Arguments
/// * `character` - The character.
///
/// # Returns
/// 2, 3 or 4 dashes, or `None` for solid lines.
fn dashes(character: char) -> Option<u8> {
    match character {
        '┄'..='┇' => Some(3),
        '┈'..='┋' => Some(4),
        '╌'..='╏' => Some(2),
        _ => None,
    }
}

/// Looks up the arms of a box-drawing line character.
///
/// # Arguments
/// * `character` - The character.
///
/// # Returns
/// The arms, or `None` when the character is not a drawn line.
fn line_arms(character: char) -> Option<Arms> {
    let code = u32::from(character);
    let index = |start: u32| usize::try_from(code - start).ok();
    match character {
        '─'..='╋' => index(0x2500).map(|offset| arms(SOLID_LINES[offset])),
        '╌'..='╏' => index(0x254C).map(|offset| arms(SOLID_LINES[offset])),
        '╴'..='╿' => index(0x2574).map(|offset| arms(HALF_LINES[offset])),
        _ => DOUBLE_LINES
            .iter()
            .find(|(candidate, _)| *candidate == character)
            .map(|(_, digits)| arms(*digits)),
    }
}

/// Draws solid or dashed light and heavy lines that meet in the cell center.
///
/// # Arguments
/// * `cell` - The cell geometry.
/// * `arms` - The line weights per direction.
///
/// # Returns
/// The rectangles.
fn single_lines(cell: &Cell, arms: Arms) -> Vec<Piece> {
    let vertical = cell.thickness(arms.up).max(cell.thickness(arms.down));
    let horizontal = cell.thickness(arms.left).max(cell.thickness(arms.right));
    let mut pieces = Vec::new();
    for (arm, is_up) in [(arms.up, true), (arms.down, false)] {
        let stroke = cell.thickness(arm);
        if stroke > 0.0 {
            let join = stroke.max(horizontal);
            let x = cell.band_x(stroke);
            let y = cell.band_y(join);
            pieces.push(if is_up {
                cell.rect(x, cell.top, x + stroke, y + join)
            } else {
                cell.rect(x, y, x + stroke, cell.bottom())
            });
        }
    }
    for (arm, is_left) in [(arms.left, true), (arms.right, false)] {
        let stroke = cell.thickness(arm);
        if stroke > 0.0 {
            let join = stroke.max(vertical);
            let y = cell.band_y(stroke);
            let x = cell.band_x(join);
            pieces.push(if is_left {
                cell.rect(cell.left, y, x + join, y + stroke)
            } else {
                cell.rect(x, y, cell.right(), y + stroke)
            });
        }
    }
    pieces
}

/// Splits each line rectangle into evenly spaced dashes.
///
/// # Arguments
/// * `cell` - The cell geometry.
/// * `pieces` - The solid line rectangles.
/// * `count` - Dashes per cell.
///
/// # Returns
/// The dash rectangles.
fn dash(cell: &Cell, pieces: Vec<Piece>, count: u8) -> Vec<Piece> {
    let count_f = f32::from(count);
    pieces
        .into_iter()
        .flat_map(|piece| {
            let Piece::Rect { bounds, .. } = piece else {
                return Vec::new();
            };
            let (left, top) = (f32::from(bounds.left()), f32::from(bounds.top()));
            let (right, bottom) = (f32::from(bounds.right()), f32::from(bounds.bottom()));
            let horizontal = right - left > bottom - top;
            (0..count)
                .map(|index| {
                    let start = f32::from(index) / count_f + 0.25 / count_f;
                    let end = start + 0.5 / count_f;
                    if horizontal {
                        let span = cell.width;
                        cell.rect(
                            cell.snap(cell.left + span * start),
                            top,
                            cell.snap(cell.left + span * end),
                            bottom,
                        )
                    } else {
                        let span = cell.height;
                        cell.rect(
                            left,
                            cell.snap(cell.top + span * start),
                            right,
                            cell.snap(cell.top + span * end),
                        )
                    }
                })
                .collect()
        })
        .collect()
}

/// Draws double lines whose inner and outer strokes close at the corners.
///
/// # Arguments
/// * `cell` - The cell geometry.
/// * `arms` - Directions that carry a double line.
///
/// # Returns
/// The rectangles.
fn double_lines(cell: &Cell, arms: Arms) -> Vec<Piece> {
    let t = cell.light;
    let x = cell.band_x(3.0 * t);
    let y = cell.band_y(3.0 * t);
    let has = |weight: Weight| weight == Weight::Double;
    let reach = |side: Weight, near: f32, far: f32| if has(side) { near } else { far };
    let mut pieces = Vec::new();
    if has(arms.up) {
        pieces.push(cell.rect(x, cell.top, x + t, reach(arms.left, y + t, y + 3.0 * t)));
        pieces.push(cell.rect(
            x + 2.0 * t,
            cell.top,
            x + 3.0 * t,
            reach(arms.right, y + t, y + 3.0 * t),
        ));
    }
    if has(arms.down) {
        pieces.push(cell.rect(x, reach(arms.left, y + 2.0 * t, y), x + t, cell.bottom()));
        pieces.push(cell.rect(
            x + 2.0 * t,
            reach(arms.right, y + 2.0 * t, y),
            x + 3.0 * t,
            cell.bottom(),
        ));
    }
    if has(arms.left) {
        pieces.push(cell.rect(cell.left, y, reach(arms.up, x + t, x + 3.0 * t), y + t));
        pieces.push(cell.rect(
            cell.left,
            y + 2.0 * t,
            reach(arms.down, x + t, x + 3.0 * t),
            y + 3.0 * t,
        ));
    }
    if has(arms.right) {
        pieces.push(cell.rect(reach(arms.up, x + 2.0 * t, x), y, cell.right(), y + t));
        pieces.push(cell.rect(
            reach(arms.down, x + 2.0 * t, x),
            y + 2.0 * t,
            cell.right(),
            y + 3.0 * t,
        ));
    }
    pieces
}

/// Draws a rounded corner as the visible quarter of a bordered rounded rectangle.
///
/// # Arguments
/// * `cell` - The cell geometry.
/// * `corner` - Which corner of the rounded rectangle the arc is.
///
/// # Returns
/// The arc piece.
fn arc(cell: &Cell, corner: Corner) -> Piece {
    let t = cell.light;
    let x = cell.band_x(t);
    let y = cell.band_y(t);
    let (left, right) = match corner {
        Corner::TopLeft | Corner::BottomLeft => (x, cell.right()),
        Corner::TopRight | Corner::BottomRight => (cell.left, x + t),
    };
    let (top, bottom) = match corner {
        Corner::TopLeft | Corner::TopRight => (y, cell.bottom()),
        Corner::BottomLeft | Corner::BottomRight => (cell.top, y + t),
    };
    let radius = (right - left).min(bottom - top).min(cell.width / 2.0);
    Piece::Arc {
        bounds: Bounds::new(
            point(px(left), px(top)),
            size(px(right - left), px(bottom - top)),
        ),
        corner,
        thickness: px(t),
        radius: px(radius),
    }
}

/// Draws a block element as filled fractions of the cell.
///
/// # Arguments
/// * `cell` - The cell geometry.
/// * `character` - A character in U+2580..=U+259F.
///
/// # Returns
/// The rectangles, or `None` for characters outside the block range.
fn block(cell: &Cell, character: char) -> Option<Vec<Piece>> {
    let (left, top, right, bottom) = (cell.left, cell.top, cell.right(), cell.bottom());
    let x_at = |fraction: f32| cell.snap(left + cell.width * fraction);
    let y_at = |fraction: f32| cell.snap(top + cell.height * fraction);
    let code = u32::from(character);
    let piece = match character {
        '▀' => cell.rect(left, top, right, y_at(0.5)),
        '▁'..='█' => {
            let eighths = (code - 0x2580) as f32;
            cell.rect(left, y_at(1.0 - eighths / EIGHTHS), right, bottom)
        }
        '▉'..='▏' => {
            let eighths = (0x2590 - code) as f32;
            cell.rect(left, top, x_at(eighths / EIGHTHS), bottom)
        }
        '▐' => cell.rect(x_at(0.5), top, right, bottom),
        '░'..='▓' => cell.shade(left, top, right, bottom, SHADES[(code - 0x2591) as usize]),
        '▔' => cell.rect(left, top, right, y_at(1.0 / EIGHTHS)),
        '▕' => cell.rect(x_at(1.0 - 1.0 / EIGHTHS), top, right, bottom),
        '▖'..='▟' => return Some(quadrants(cell, character)),
        _ => return None,
    };
    Some(vec![piece])
}

/// Draws the quadrant block elements.
///
/// # Arguments
/// * `cell` - The cell geometry.
/// * `character` - A character in U+2596..=U+259F.
///
/// # Returns
/// One rectangle per filled quadrant.
fn quadrants(cell: &Cell, character: char) -> Vec<Piece> {
    const MASKS: [u8; 10] = [
        LOWER_LEFT,
        LOWER_RIGHT,
        UPPER_LEFT,
        UPPER_LEFT | LOWER_LEFT | LOWER_RIGHT,
        UPPER_LEFT | LOWER_RIGHT,
        UPPER_LEFT | UPPER_RIGHT | LOWER_LEFT,
        UPPER_LEFT | UPPER_RIGHT | LOWER_RIGHT,
        UPPER_RIGHT,
        UPPER_RIGHT | LOWER_LEFT,
        UPPER_RIGHT | LOWER_LEFT | LOWER_RIGHT,
    ];
    let mask = MASKS[(u32::from(character) - 0x2596) as usize];
    let middle_x = cell.snap(cell.left + cell.width / 2.0);
    let middle_y = cell.snap(cell.top + cell.height / 2.0);
    [
        (UPPER_LEFT, cell.left, cell.top, middle_x, middle_y),
        (UPPER_RIGHT, middle_x, cell.top, cell.right(), middle_y),
        (LOWER_LEFT, cell.left, middle_y, middle_x, cell.bottom()),
        (LOWER_RIGHT, middle_x, middle_y, cell.right(), cell.bottom()),
    ]
    .into_iter()
    .filter(|(bit, ..)| mask & bit != 0)
    .map(|(_, left, top, right, bottom)| cell.rect(left, top, right, bottom))
    .collect()
}

/// Draws a box-drawing or block-element character to fill its cell exactly.
///
/// # Arguments
/// * `character` - The character.
/// * `bounds` - The cell bounds.
/// * `scale` - Device pixels per logical pixel.
///
/// # Returns
/// The pieces, or `None` when the font should draw the character.
pub fn draw(character: char, bounds: Bounds<Pixels>, scale: f32) -> Option<Vec<Piece>> {
    let cell = Cell::new(bounds, scale);
    let corner = match character {
        '╭' => Some(Corner::TopLeft),
        '╮' => Some(Corner::TopRight),
        '╯' => Some(Corner::BottomRight),
        '╰' => Some(Corner::BottomLeft),
        _ => None,
    };
    if let Some(corner) = corner {
        return Some(vec![arc(&cell, corner)]);
    }
    if let Some(arms) = line_arms(character) {
        let double = [arms.up, arms.right, arms.down, arms.left].contains(&Weight::Double);
        let pieces = if double {
            double_lines(&cell, arms)
        } else {
            single_lines(&cell, arms)
        };
        return Some(match dashes(character) {
            Some(count) => dash(&cell, pieces, count),
            None => pieces,
        });
    }
    block(&cell, character)
}

/// Paints the pieces of a drawn glyph.
///
/// # Arguments
/// * `pieces` - The pieces from [`draw`].
/// * `color` - The glyph color.
/// * `window` - The window.
pub fn paint(pieces: &[Piece], color: Hsla, window: &mut Window) {
    for piece in pieces {
        match piece {
            Piece::Rect { bounds, alpha } => {
                window.paint_quad(gpui::fill(*bounds, color.opacity(*alpha)));
            }
            Piece::Arc {
                bounds,
                corner,
                thickness,
                radius,
            } => {
                let zero = px(0.0);
                let (corners, edges) = match corner {
                    Corner::TopLeft => (
                        Corners {
                            top_left: *radius,
                            top_right: zero,
                            bottom_right: zero,
                            bottom_left: zero,
                        },
                        Edges {
                            top: *thickness,
                            right: zero,
                            bottom: zero,
                            left: *thickness,
                        },
                    ),
                    Corner::TopRight => (
                        Corners {
                            top_left: zero,
                            top_right: *radius,
                            bottom_right: zero,
                            bottom_left: zero,
                        },
                        Edges {
                            top: *thickness,
                            right: *thickness,
                            bottom: zero,
                            left: zero,
                        },
                    ),
                    Corner::BottomRight => (
                        Corners {
                            top_left: zero,
                            top_right: zero,
                            bottom_right: *radius,
                            bottom_left: zero,
                        },
                        Edges {
                            top: zero,
                            right: *thickness,
                            bottom: *thickness,
                            left: zero,
                        },
                    ),
                    Corner::BottomLeft => (
                        Corners {
                            top_left: zero,
                            top_right: zero,
                            bottom_right: zero,
                            bottom_left: *radius,
                        },
                        Edges {
                            top: zero,
                            right: zero,
                            bottom: *thickness,
                            left: *thickness,
                        },
                    ),
                };
                window.paint_quad(quad(
                    *bounds,
                    corners,
                    transparent_black(),
                    edges,
                    color,
                    BorderStyle::Solid,
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell() -> Bounds<Pixels> {
        Bounds::new(point(px(0.0), px(0.0)), size(px(8.0), px(16.0)))
    }

    fn rects(pieces: &[Piece]) -> Vec<(f32, f32, f32, f32)> {
        pieces
            .iter()
            .filter_map(|piece| match piece {
                Piece::Rect { bounds, .. } => Some((
                    f32::from(bounds.left()),
                    f32::from(bounds.top()),
                    f32::from(bounds.right()),
                    f32::from(bounds.bottom()),
                )),
                Piece::Arc { .. } => None,
            })
            .collect()
    }

    #[test]
    fn vertical_line_spans_the_whole_cell() {
        let pieces = draw('│', cell(), 2.0).unwrap_or_default();
        let spans = rects(&pieces);
        assert_eq!(spans.first().map(|span| span.1), Some(0.0));
        assert_eq!(spans.last().map(|span| span.3), Some(16.0));
        assert!(spans.iter().all(|span| span.0 == 3.5 && span.2 == 4.5));
    }

    #[test]
    fn corners_join_and_tables_cover_the_ranges() {
        let spans = rects(&draw('┌', cell(), 2.0).unwrap_or_default());
        assert_eq!(spans, vec![(3.5, 7.5, 4.5, 16.0), (3.5, 7.5, 8.0, 8.5)]);
        for character in ('─'..='╿').chain('▀'..='▟') {
            let drawn = draw(character, cell(), 2.0).is_some();
            let mixed = ('╒'..='╬').contains(&character) && line_arms(character).is_none();
            let diagonal = ('╱'..='╳').contains(&character);
            assert_eq!(drawn, !(mixed || diagonal), "{character}");
        }
    }

    #[test]
    fn blocks_fill_fractions() {
        let spans = rects(&draw('▄', cell(), 2.0).unwrap_or_default());
        assert_eq!(spans, vec![(0.0, 8.0, 8.0, 16.0)]);
        let spans = rects(&draw('▙', cell(), 2.0).unwrap_or_default());
        assert_eq!(spans.len(), 3);
        assert!(matches!(
            draw('▒', cell(), 2.0).as_deref(),
            Some([Piece::Rect { alpha, .. }]) if (*alpha - 0.5).abs() < f32::EPSILON
        ));
    }
}
