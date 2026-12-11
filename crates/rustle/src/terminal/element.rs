use std::time::Instant;

use gpui::{
    App, BorderStyle, Bounds, CursorStyle, DispatchPhase, Element, ElementId, Entity,
    GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent, ShapedLine, SharedString,
    StrikethroughStyle, Style, TextAlign, TextRun as GpuiTextRun, UnderlineStyle, Window, fill,
    outline, point, px, relative, size,
};
use rustle_core::metrics::spacing;
use rustle_core::theme::Theme;
use rustle_term::{CursorShape, Snapshot, TextRun, UnderlineStyle as TermUnderline};
use rustle_ui::state::{ToHsla, UiExt};

use super::TerminalSettings;
use super::blocks::{Chrome, ChromeKind};
use super::glyphs::{self, Piece};
use super::input::TerminalInputHandler;
use super::metrics::{CellMetrics, PaneLayout, terminal_font};
use super::pane::TerminalPane;

const BEAM_WIDTH: f32 = 2.0;
const UNDERLINE_CURSOR_HEIGHT: f32 = 2.0;
const DECORATION_THICKNESS: f32 = 1.0;
const UNDERLINE_POSITION: f32 = 0.84;
const STRIKE_POSITION: f32 = 0.52;
const SCROLL_THUMB_WIDTH: f32 = 4.0;
const SCROLL_THUMB_MIN: f32 = 24.0;
const STATS_FONT_SIZE: f32 = 11.0;
const RAIL_WIDTH: f32 = 3.0;
const SELECTED_FILL_ALPHA: f32 = 0.08;

struct PaintedText {
    origin: Point<Pixels>,
    line: ShapedLine,
}

struct DrawnGlyph {
    pieces: Vec<Piece>,
    color: Hsla,
}

struct Decoration {
    origin: Point<Pixels>,
    width: Pixels,
    color: Hsla,
    style: TermUnderline,
    strike: bool,
}

struct CursorPaint {
    bounds: Bounds<Pixels>,
    shape: CursorShape,
    color: Hsla,
    glyph: Option<PaintedText>,
}

struct ImePaint {
    bounds: Bounds<Pixels>,
    text: PaintedText,
}

pub struct Prepared {
    layout: PaneLayout,
    snapshot: Snapshot,
    chrome: Vec<(Bounds<Pixels>, Hsla)>,
    hitbox: Hitbox,
    texts: Vec<PaintedText>,
    drawn: Vec<DrawnGlyph>,
    decorations: Vec<Decoration>,
    cursor: Option<CursorPaint>,
    ime: Option<ImePaint>,
    pointing: bool,
    selection_color: Hsla,
    thumb: Option<(Bounds<Pixels>, Hsla)>,
    stats: Option<(Bounds<Pixels>, PaintedText, Hsla)>,
    started: Instant,
}

pub struct TerminalElement {
    pane: Entity<TerminalPane>,
}

impl TerminalElement {
    /// Creates the element that paints a pane's grid.
    ///
    /// # Arguments
    /// * `pane` - The pane to paint.
    ///
    /// # Returns
    /// The element.
    pub fn new(pane: Entity<TerminalPane>) -> Self {
        Self { pane }
    }
}

/// Shapes one text run with the terminal font.
///
/// # Arguments
/// * `run` - The run of cells.
/// * `color` - The glyph color.
/// * `metrics` - The cell size, used to snap narrow glyphs to the grid.
/// * `window` - The window, for its text system.
///
/// # Returns
/// The shaped line.
fn shape_run(run: &TextRun, color: Hsla, metrics: &CellMetrics, window: &Window) -> ShapedLine {
    let text = SharedString::from(run.text.clone());
    let style = GpuiTextRun {
        len: text.len(),
        font: terminal_font(run.bold, run.italic),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let force_width = (!run.wide).then_some(metrics.width);
    window
        .text_system()
        .shape_line(text, metrics.font_size, &[style], force_width)
}

/// Draws a one-character box-drawing or block run without the font.
///
/// # Arguments
/// * `run` - The run.
/// * `bounds` - Its cell bounds.
/// * `scale` - Device pixels per logical pixel.
///
/// # Returns
/// The drawn glyph, or `None` when the font should render the run.
fn draw_run(run: &TextRun, bounds: Bounds<Pixels>, scale: f32) -> Option<DrawnGlyph> {
    let mut characters = run.text.chars();
    let character = characters.next().filter(|_| run.drawn())?;
    if characters.next().is_some() {
        return None;
    }
    glyphs::draw(character, bounds, scale).map(|pieces| DrawnGlyph {
        pieces,
        color: run.color.hsla(),
    })
}

/// Shapes the visible rows into positioned lines, drawn glyphs and decorations.
///
/// # Arguments
/// * `snapshot` - The terminal snapshot.
/// * `layout` - The pane layout.
/// * `window` - The window, for its text system and scale factor.
///
/// # Returns
/// Text lines, drawn box glyphs and underline / strikethrough runs.
fn shape_rows(
    snapshot: &Snapshot,
    layout: &PaneLayout,
    window: &Window,
) -> (Vec<PaintedText>, Vec<DrawnGlyph>, Vec<Decoration>) {
    let mut texts = Vec::new();
    let mut drawn = Vec::new();
    let mut decorations = Vec::new();
    let scale = window.scale_factor();
    for (row, cells) in snapshot.rows.iter().enumerate() {
        let row = u16::try_from(row).unwrap_or(u16::MAX);
        for run in &cells.text {
            let bounds = layout.cell_bounds(row, run.column, run.cells);
            if let Some(glyph) = draw_run(run, bounds, scale) {
                drawn.push(glyph);
            } else if run.text.chars().any(|character| character != ' ') {
                texts.push(PaintedText {
                    origin: bounds.origin,
                    line: shape_run(run, run.color.hsla(), &layout.metrics, window),
                });
            }
            if run.underline != TermUnderline::None || run.strikethrough {
                decorations.push(Decoration {
                    origin: bounds.origin,
                    width: bounds.size.width,
                    color: run.underline_color.hsla(),
                    style: run.underline,
                    strike: run.strikethrough,
                });
            }
        }
    }
    (texts, drawn, decorations)
}

/// Computes the scrollback position indicator.
///
/// # Arguments
/// * `snapshot` - The terminal snapshot.
/// * `layout` - The pane layout.
///
/// # Returns
/// The thumb rectangle, or `None` when viewing the live screen.
fn scroll_thumb(snapshot: &Snapshot, layout: &PaneLayout) -> Option<Bounds<Pixels>> {
    if snapshot.display_offset == 0 || snapshot.history_size == 0 {
        return None;
    }
    let rows = snapshot.rows.len() as f32;
    let total = snapshot.history_size as f32 + rows;
    let track = layout.bounds.size.height - px(2.0 * spacing::S4);
    let height = (track * (rows / total)).max(px(SCROLL_THUMB_MIN));
    let progress =
        (snapshot.history_size - snapshot.display_offset) as f32 / snapshot.history_size as f32;
    let top = layout.bounds.top() + px(spacing::S4) + (track - height) * progress;
    Some(Bounds::new(
        point(
            layout.bounds.right() - px(SCROLL_THUMB_WIDTH + spacing::S4 / 2.0),
            top,
        ),
        size(px(SCROLL_THUMB_WIDTH), height),
    ))
}

/// Turns block decorations into colored rectangles, fills first and edges last.
///
/// # Arguments
/// * `chrome` - The decorations, in viewport rows.
/// * `layout` - The pane grid.
/// * `theme` - The UI theme.
///
/// # Returns
/// Rectangles in paint order.
fn chrome_quads(
    chrome: &[Chrome],
    layout: &PaneLayout,
    theme: &Theme,
) -> Vec<(Bounds<Pixels>, Hsla)> {
    let height = layout.metrics.height;
    let left = layout.bounds.left();
    let width = layout.bounds.size.width;
    let top = |row: i64| layout.origin().y + height * row as f32;
    let band = |item: &Chrome| {
        Bounds::new(
            point(left, top(item.row)),
            size(width, height * item.rows as f32),
        )
    };
    let rail = |item: &Chrome| {
        Bounds::new(
            point(left, top(item.row)),
            size(px(RAIL_WIDTH), height * item.rows as f32),
        )
    };
    let line = |y: Pixels| Bounds::new(point(left, y), size(width, px(1.0)));
    let mut fills = Vec::new();
    let mut sticky = Vec::new();
    let mut edges = Vec::new();
    for item in chrome {
        match item.kind {
            ChromeKind::Separator => edges.push((
                line(top(item.row) - height / 2.0),
                theme.border.subtle.hsla(),
            )),
            ChromeKind::Failed => {
                fills.push((band(item), theme.block.failed_fill.hsla()));
                edges.push((rail(item), theme.block.failed_rail.hsla()));
            }
            ChromeKind::Selected => {
                let color = theme.block.selected_border;
                fills.push((band(item), color.with_alpha(SELECTED_FILL_ALPHA).hsla()));
                edges.push((rail(item), color.hsla()));
            }
            ChromeKind::Sticky => {
                sticky.push((band(item), theme.surface[1].hsla()));
                edges.push((
                    line(top(item.row + item.rows) - px(1.0)),
                    theme.border.subtle.hsla(),
                ));
            }
        }
    }
    fills.extend(sticky);
    fills.extend(edges);
    fills
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepared;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let started = Instant::now();
        let settings = TerminalSettings::get(cx);
        let metrics = CellMetrics::measure(window, settings.font_size);
        let layout = PaneLayout::new(bounds, metrics);
        self.pane.update(cx, |pane, cx| pane.set_layout(layout, cx));
        let composed = self
            .pane
            .update(cx, |pane, cx| pane.compose_blocks(&layout, cx));
        let theme = cx.theme().clone();
        let pane = self.pane.read(cx);
        let link_hover = pane.link_hover();
        let (snapshot, chrome) = match composed {
            Some(composition) => (
                composition.snapshot,
                chrome_quads(&composition.chrome, &layout, &theme),
            ),
            None => (pane.terminal().lock().snapshot(link_hover), Vec::new()),
        };
        let focused = pane.focus().is_focused(window) && window.is_window_active();
        let (texts, drawn, decorations) = shape_rows(&snapshot, &layout, window);
        let ime = pane.ime().cloned();
        let cursor = snapshot
            .cursor
            .as_ref()
            .filter(|_| ime.is_none())
            .map(|cursor| {
                let bounds = layout.cell_bounds(cursor.row, cursor.column, cursor.cells);
                let shape = match cursor.shape {
                    CursorShape::Block if !focused => CursorShape::HollowBlock,
                    shape => shape,
                };
                let glyph = cursor
                    .glyph
                    .as_ref()
                    .filter(|_| shape == CursorShape::Block)
                    .map(|glyph| PaintedText {
                        origin: bounds.origin,
                        line: shape_run(glyph, glyph.color.hsla(), &metrics, window),
                    });
                CursorPaint {
                    bounds,
                    shape,
                    color: cursor.color.hsla(),
                    glyph,
                }
            });
        let ime = ime.zip(snapshot.cursor.as_ref()).map(|(ime, cursor)| {
            let origin = layout.cell_bounds(cursor.row, cursor.column, 1).origin;
            let text = SharedString::from(ime.text);
            let run = GpuiTextRun {
                len: text.len(),
                font: terminal_font(false, false),
                color: theme.foreground.hsla(),
                background_color: None,
                underline: Some(UnderlineStyle {
                    thickness: px(DECORATION_THICKNESS),
                    color: Some(theme.accent.hsla()),
                    wavy: false,
                }),
                strikethrough: None,
            };
            let line = window
                .text_system()
                .shape_line(text, metrics.font_size, &[run], None);
            ImePaint {
                bounds: Bounds::new(origin, size(line.width + px(BEAM_WIDTH), metrics.height)),
                text: PaintedText { origin, line },
            }
        });
        let thumb =
            scroll_thumb(&snapshot, &layout).map(|bounds| (bounds, theme.text.tertiary.hsla()));
        let stats = settings.show_stats.then(|| {
            let label = SharedString::from(pane.frames_label());
            let font = window.text_style().font();
            let run = GpuiTextRun {
                len: label.len(),
                font,
                color: theme.text.secondary.hsla(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window
                .text_system()
                .shape_line(label, px(STATS_FONT_SIZE), &[run], None);
            let padding = px(spacing::S6);
            let height = px(STATS_FONT_SIZE + 2.0 * spacing::S4);
            let width = line.width + padding * 2.0;
            let origin = point(
                bounds.right() - width - px(spacing::S8),
                bounds.top() + px(spacing::S8),
            );
            (
                Bounds::new(origin, size(width, height)),
                PaintedText {
                    origin: point(origin.x + padding, origin.y),
                    line,
                },
                theme.surface[1].hsla(),
            )
        });
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        Prepared {
            layout,
            snapshot,
            chrome,
            hitbox,
            texts,
            drawn,
            decorations,
            cursor,
            ime,
            pointing: link_hover.is_some() || pane.block_link_hovered(),
            selection_color: theme.selection.hsla(),
            thumb,
            stats,
            started,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepared: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = prepared.layout;
        let cell_height = layout.metrics.height;
        self.register_input(prepared, window, cx);
        self.register_mouse(&prepared.hitbox, window);
        let cursor_style = if prepared.pointing {
            CursorStyle::PointingHand
        } else {
            CursorStyle::IBeam
        };
        window.set_cursor_style(cursor_style, &prepared.hitbox);
        window.paint_quad(fill(bounds, prepared.snapshot.background.hsla()));
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for (rect, color) in &prepared.chrome {
                window.paint_quad(fill(*rect, *color));
            }
            for (row, cells) in prepared.snapshot.rows.iter().enumerate() {
                let row = u16::try_from(row).unwrap_or(u16::MAX);
                for run in &cells.backgrounds {
                    let rect = layout.cell_bounds(row, run.column, run.cells);
                    window.paint_quad(fill(rect, run.color.hsla()));
                }
            }
            for span in &prepared.snapshot.selection {
                let rect = layout.cell_bounds(span.row, span.column, span.cells);
                window.paint_quad(fill(rect, prepared.selection_color));
            }
            for text in &prepared.texts {
                text.line
                    .paint(text.origin, cell_height, TextAlign::Left, None, window, cx)
                    .ok();
            }
            for glyph in &prepared.drawn {
                glyphs::paint(&glyph.pieces, glyph.color, window);
            }
            for decoration in &prepared.decorations {
                paint_decoration(decoration, cell_height, window);
            }
            if let Some(cursor) = &prepared.cursor {
                paint_cursor(cursor, cell_height, window, cx);
            }
            if let Some(ime) = &prepared.ime {
                window.paint_quad(fill(ime.bounds, prepared.snapshot.background.hsla()));
                ime.text
                    .line
                    .paint(
                        ime.text.origin,
                        cell_height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    )
                    .ok();
                let beam = Bounds::new(
                    point(ime.bounds.right() - px(BEAM_WIDTH), ime.bounds.top()),
                    size(px(BEAM_WIDTH), cell_height),
                );
                window.paint_quad(fill(beam, prepared.snapshot.foreground.hsla()));
            }
            if let Some((thumb, color)) = prepared.thumb {
                window.paint_quad(
                    fill(thumb, color.opacity(0.6)).corner_radii(px(SCROLL_THUMB_WIDTH / 2.0)),
                );
            }
            if let Some((pill, text, background)) = &prepared.stats {
                window.paint_quad(fill(*pill, *background).corner_radii(px(spacing::S4)));
                text.line
                    .paint(
                        text.origin,
                        pill.size.height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    )
                    .ok();
            }
        });
        let started = prepared.started;
        self.pane
            .update(cx, |pane, _| pane.frames_mut().record(started));
    }
}

impl TerminalElement {
    /// Registers the IME input handler anchored at the cursor.
    ///
    /// # Arguments
    /// * `prepared` - The prepaint state.
    /// * `window` - The window.
    /// * `cx` - Application context.
    fn register_input(&self, prepared: &Prepared, window: &mut Window, cx: &mut App) {
        let anchor = prepared
            .snapshot
            .cursor
            .as_ref()
            .map(|cursor| prepared.layout.cell_bounds(cursor.row, cursor.column, 1))
            .unwrap_or_else(|| prepared.layout.cell_bounds(0, 0, 1));
        let focus = self.pane.read(cx).focus().clone();
        window.handle_input(
            &focus,
            TerminalInputHandler::new(self.pane.clone(), anchor),
            cx,
        );
    }

    /// Routes mouse events over the grid to the pane.
    ///
    /// # Arguments
    /// * `hitbox` - The grid's hitbox.
    /// * `window` - The window.
    fn register_mouse(&self, hitbox: &Hitbox, window: &mut Window) {
        let pane = self.pane.clone();
        let target = hitbox.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && target.is_hovered(window) {
                pane.update(cx, |pane, cx| pane.mouse_down(event, window, cx));
            }
        });
        let pane = self.pane.clone();
        let target = hitbox.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                let hovered = target.is_hovered(window);
                pane.update(cx, |pane, cx| pane.mouse_move(event, hovered, cx));
            }
        });
        let pane = self.pane.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble {
                pane.update(cx, |pane, cx| pane.mouse_up(event, cx));
            }
        });
        let pane = self.pane.clone();
        let target = hitbox.clone();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && target.should_handle_scroll(window) {
                pane.update(cx, |pane, cx| pane.scroll_wheel(event, cx));
            }
        });
    }
}

/// Paints an underline variant or a strikethrough under a run.
///
/// # Arguments
/// * `decoration` - The run's decoration.
/// * `cell_height` - Row height.
/// * `window` - The window.
fn paint_decoration(decoration: &Decoration, cell_height: Pixels, window: &mut Window) {
    let thickness = px(DECORATION_THICKNESS);
    let underline_y = decoration.origin.y + cell_height * UNDERLINE_POSITION;
    let underline = |wavy| UnderlineStyle {
        thickness,
        color: Some(decoration.color),
        wavy,
    };
    match decoration.style {
        TermUnderline::None => {}
        TermUnderline::Curly => window.paint_underline(
            point(decoration.origin.x, underline_y - thickness),
            decoration.width,
            &underline(true),
        ),
        TermUnderline::Double => {
            for offset in [-thickness, thickness] {
                window.paint_underline(
                    point(decoration.origin.x, underline_y + offset),
                    decoration.width,
                    &underline(false),
                );
            }
        }
        TermUnderline::Single | TermUnderline::Dotted | TermUnderline::Dashed => window
            .paint_underline(
                point(decoration.origin.x, underline_y),
                decoration.width,
                &underline(false),
            ),
    }
    if decoration.strike {
        window.paint_strikethrough(
            point(
                decoration.origin.x,
                decoration.origin.y + cell_height * STRIKE_POSITION,
            ),
            decoration.width,
            &StrikethroughStyle {
                thickness,
                color: Some(decoration.color),
            },
        );
    }
}

/// Paints the cursor in its shape, with the glyph under a block cursor redrawn on top.
///
/// # Arguments
/// * `cursor` - The cursor to paint.
/// * `cell_height` - Row height.
/// * `window` - The window.
/// * `cx` - Application context.
fn paint_cursor(cursor: &CursorPaint, cell_height: Pixels, window: &mut Window, cx: &mut App) {
    let bounds = cursor.bounds;
    match cursor.shape {
        CursorShape::Block => {
            window.paint_quad(fill(bounds, cursor.color));
            if let Some(glyph) = &cursor.glyph {
                glyph
                    .line
                    .paint(glyph.origin, cell_height, TextAlign::Left, None, window, cx)
                    .ok();
            }
        }
        CursorShape::HollowBlock => {
            window.paint_quad(outline(bounds, cursor.color, BorderStyle::Solid));
        }
        CursorShape::Beam => window.paint_quad(fill(
            Bounds::new(bounds.origin, size(px(BEAM_WIDTH), bounds.size.height)),
            cursor.color,
        )),
        CursorShape::Underline => window.paint_quad(fill(
            Bounds::new(
                point(bounds.left(), bounds.bottom() - px(UNDERLINE_CURSOR_HEIGHT)),
                size(bounds.size.width, px(UNDERLINE_CURSOR_HEIGHT)),
            ),
            cursor.color,
        )),
    }
}
