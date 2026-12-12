use std::ops::Range;

use gpui::{
    App, Bounds, BoxShadow, ClipboardItem, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, InspectorElementId, IntoElement, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, ParentElement, Pixels, Point, Render,
    Role, ShapedLine, SharedString, Style, Styled, TextAlign, TextRun, UTF16Selection,
    UnderlineStyle, Window, actions, div, fill, point, prelude::*, px, relative, size,
};
use rustle_core::metrics::{font_size, radius, size as metric, spacing, terminal_font};

use crate::button::focus_ring;
use crate::line_edit::LineEdit;
use crate::state::{ToHsla, UiExt};

const CONTEXT: &str = "RustleInput";
const CARET_WIDTH: f32 = 1.5;
const INVALID_RING_ALPHA: f32 = 0.45;
const BULLET: &str = "•";

actions!(
    rustle_input,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        Left,
        Right,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        SelectAll,
        Copy,
        Cut,
        Paste,
        Undo,
        Redo,
        ShowCharacterPalette,
    ]
);

/// Binds the text input keys.
///
/// # Arguments
/// * `cx` - Application context receiving the bindings.
pub fn bind_input_keys(cx: &mut App) {
    let context = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("alt-backspace", DeleteWordLeft, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("alt-left", WordLeft, context),
        KeyBinding::new("alt-right", WordRight, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("alt-shift-left", SelectWordLeft, context),
        KeyBinding::new("alt-shift-right", SelectWordRight, context),
        KeyBinding::new("cmd-left", Home, context),
        KeyBinding::new("cmd-right", End, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("cmd-shift-left", SelectHome, context),
        KeyBinding::new("cmd-shift-right", SelectEnd, context),
        KeyBinding::new("cmd-a", SelectAll, context),
        KeyBinding::new("cmd-c", Copy, context),
        KeyBinding::new("cmd-x", Cut, context),
        KeyBinding::new("cmd-v", Paste, context),
        KeyBinding::new("cmd-z", Undo, context),
        KeyBinding::new("cmd-shift-z", Redo, context),
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, context),
    ]);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputEvent {
    Changed(String),
}

pub struct TextInput {
    focus: FocusHandle,
    edit: LineEdit,
    placeholder: SharedString,
    scroll_x: Pixels,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    selecting: bool,
    invalid: bool,
    mono: bool,
    masked: bool,
}

impl EventEmitter<InputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextInput {
    /// Creates an empty single-line input.
    ///
    /// # Arguments
    /// * `placeholder` - Hint shown while empty.
    /// * `cx` - The input's context.
    ///
    /// # Returns
    /// The input.
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            edit: LineEdit::default(),
            placeholder: placeholder.into(),
            scroll_x: px(0.0),
            last_layout: None,
            last_bounds: None,
            selecting: false,
            invalid: false,
            mono: false,
            masked: false,
        }
    }

    /// Shows a bullet for every character and keeps the text off the clipboard, for secrets.
    ///
    /// # Returns
    /// The input.
    pub fn masked(mut self) -> Self {
        self.masked = true;
        self
    }

    /// Maps a byte offset in the text to the same place in the drawn text.
    ///
    /// # Arguments
    /// * `offset` - Byte offset in the text.
    ///
    /// # Returns
    /// The byte offset in what is drawn.
    fn shown_offset(&self, offset: usize) -> usize {
        if self.masked {
            bullet_offset(self.edit.text(), offset)
        } else {
            offset
        }
    }

    /// Maps a byte offset in the drawn text back to the text.
    ///
    /// # Arguments
    /// * `shown` - Byte offset in what is drawn.
    ///
    /// # Returns
    /// The byte offset in the text.
    fn text_offset(&self, shown: usize) -> usize {
        if self.masked {
            text_offset_of_bullet(self.edit.text(), shown)
        } else {
            shown
        }
    }

    /// Draws the text in the terminal's monospaced font, for names and commands.
    ///
    /// # Returns
    /// The input.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// Marks the content as invalid, which draws the border and focus ring in the error color.
    ///
    /// # Arguments
    /// * `invalid` - True while the content has an error.
    /// * `cx` - The input's context.
    pub fn set_invalid(&mut self, invalid: bool, cx: &mut Context<Self>) {
        if self.invalid != invalid {
            self.invalid = invalid;
            cx.notify();
        }
    }

    /// Returns the content.
    ///
    /// # Returns
    /// The text.
    pub fn text(&self) -> &str {
        self.edit.text()
    }

    /// Replaces the content.
    ///
    /// # Arguments
    /// * `text` - The new text.
    /// * `cx` - The input's context.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.edit.set_text(text);
        self.changed(cx);
    }

    /// Replaces the content and selects all of it.
    ///
    /// # Arguments
    /// * `text` - The new text.
    /// * `cx` - The input's context.
    pub fn set_text_selected(&mut self, text: &str, cx: &mut Context<Self>) {
        self.edit.set_text(text);
        self.edit.select_all();
        self.changed(cx);
    }

    /// Replaces the placeholder.
    ///
    /// # Arguments
    /// * `placeholder` - The new hint.
    /// * `cx` - The input's context.
    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let placeholder = placeholder.into();
        if self.placeholder != placeholder {
            self.placeholder = placeholder;
            cx.notify();
        }
    }

    /// Notifies observers and accessibility that the text changed.
    ///
    /// # Arguments
    /// * `cx` - The input's context.
    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(InputEvent::Changed(self.edit.text().to_string()));
        cx.notify();
    }

    /// Moves the caret, dropping the selection.
    ///
    /// # Arguments
    /// * `offset` - Byte offset.
    /// * `window` - The window.
    /// * `cx` - The input's context.
    fn move_to(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.edit.move_to(offset);
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    /// Extends the selection to an offset.
    ///
    /// # Arguments
    /// * `offset` - Byte offset.
    /// * `window` - The window.
    /// * `cx` - The input's context.
    fn select_to(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.edit.select_to(offset);
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    /// Deletes the selection, or the range up to an offset when nothing is selected.
    ///
    /// # Arguments
    /// * `target` - Where the deletion extends to without a selection.
    /// * `window` - The window.
    /// * `cx` - The input's context.
    fn delete_toward(&mut self, target: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit.selection().is_empty() {
            if target == self.edit.cursor() {
                return;
            }
            self.edit.select_to(target);
        }
        self.edit.replace(None, "");
        window.notify_text_input_changed(&self.focus);
        self.changed(cx);
    }

    /// Handles Backspace.
    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.edit.previous_boundary(self.edit.cursor());
        self.delete_toward(target, window, cx);
    }

    /// Handles forward Delete.
    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.edit.next_boundary(self.edit.cursor());
        self.delete_toward(target, window, cx);
    }

    /// Handles Option-Backspace.
    fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.edit.previous_word(self.edit.cursor());
        self.delete_toward(target, window, cx);
    }

    /// Handles Left.
    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        let selection = self.edit.selection();
        let target = if selection.is_empty() {
            self.edit.previous_boundary(self.edit.cursor())
        } else {
            selection.start
        };
        self.move_to(target, window, cx);
    }

    /// Handles Right.
    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        let selection = self.edit.selection();
        let target = if selection.is_empty() {
            self.edit.next_boundary(self.edit.cursor())
        } else {
            selection.end
        };
        self.move_to(target, window, cx);
    }

    /// Handles Option-Left.
    fn word_left(&mut self, _: &WordLeft, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.edit.previous_word(self.edit.cursor());
        self.move_to(target, window, cx);
    }

    /// Handles Option-Right.
    fn word_right(&mut self, _: &WordRight, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.edit.next_word(self.edit.cursor());
        self.move_to(target, window, cx);
    }

    /// Handles Shift-Left.
    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.edit.previous_boundary(self.edit.cursor());
        self.select_to(target, window, cx);
    }

    /// Handles Shift-Right.
    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.edit.next_boundary(self.edit.cursor());
        self.select_to(target, window, cx);
    }

    /// Handles Option-Shift-Left.
    fn select_word_left(
        &mut self,
        _: &SelectWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.edit.previous_word(self.edit.cursor());
        self.select_to(target, window, cx);
    }

    /// Handles Option-Shift-Right.
    fn select_word_right(
        &mut self,
        _: &SelectWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.edit.next_word(self.edit.cursor());
        self.select_to(target, window, cx);
    }

    /// Handles Home and Command-Left.
    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }

    /// Handles End and Command-Right.
    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        let end = self.edit.text().len();
        self.move_to(end, window, cx);
    }

    /// Handles Command-Shift-Left.
    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, window, cx);
    }

    /// Handles Command-Shift-Right.
    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        let end = self.edit.text().len();
        self.select_to(end, window, cx);
    }

    /// Handles Command-A.
    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.edit.select_all();
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    /// Handles Command-C.
    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        if self.masked {
            return;
        }
        let selected = self.edit.selected_text();
        if !selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected.to_string()));
        }
    }

    /// Handles Command-X.
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.masked {
            return;
        }
        let selected = self.edit.selected_text().to_string();
        if !selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected));
            self.edit.replace(None, "");
            window.notify_text_input_changed(&self.focus);
            self.changed(cx);
        }
    }

    /// Handles Command-V.
    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.edit.replace(None, &text);
            window.notify_text_input_changed(&self.focus);
            self.changed(cx);
        }
    }

    /// Handles Command-Z.
    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit.undo() {
            window.notify_text_input_changed(&self.focus);
            self.changed(cx);
        }
    }

    /// Handles Command-Shift-Z.
    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit.redo() {
            window.notify_text_input_changed(&self.focus);
            self.changed(cx);
        }
    }

    /// Opens the emoji and symbols palette.
    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    /// Starts a mouse selection.
    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selecting = true;
        let offset = self.index_for_position(event.position);
        if event.modifiers.shift {
            self.select_to(offset, window, cx);
        } else {
            self.move_to(offset, window, cx);
        }
        if event.click_count == 2 {
            let start = self.edit.previous_word(offset.saturating_add(1));
            let end = self.edit.next_word(start);
            self.edit.move_to(start);
            self.select_to(end, window, cx);
        } else if event.click_count >= 3 {
            self.edit.select_all();
            cx.notify();
        }
    }

    /// Ends a mouse selection.
    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.selecting = false;
    }

    /// Extends a mouse selection.
    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selecting {
            let offset = self.index_for_position(event.position);
            self.select_to(offset, window, cx);
        }
    }

    /// Maps a window position to a byte offset using the last layout.
    ///
    /// # Arguments
    /// * `position` - Point in window coordinates.
    ///
    /// # Returns
    /// The closest byte offset.
    fn index_for_position(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(line)) = (self.last_bounds, self.last_layout.as_ref()) else {
            return 0;
        };
        if self.edit.text().is_empty() {
            return 0;
        }
        self.text_offset(line.closest_index_for_x(position.x - bounds.left() + self.scroll_x))
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.edit.range_from_utf16(&range_utf16);
        actual_range.replace(self.edit.range_to_utf16(&range));
        Some(self.edit.text()[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.edit.range_to_utf16(&self.edit.selection()),
            reversed: self.edit.is_reversed(),
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.edit.range_from_utf16(&range_utf16);
        self.edit.move_to(range.start);
        self.select_to(range.end, window, cx);
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.edit.to_utf16(self.edit.text().len()))
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.edit
            .marked()
            .map(|range| self.edit.range_to_utf16(&range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit.unmark();
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16.map(|range| self.edit.range_from_utf16(&range));
        self.edit.replace(range, new_text);
        window.notify_text_input_changed(&self.focus);
        self.changed(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16.map(|range| self.edit.range_from_utf16(&range));
        let selected = new_selected_range_utf16.map(|selected| {
            utf16_prefix_bytes(new_text, selected.start)..utf16_prefix_bytes(new_text, selected.end)
        });
        self.edit.replace_and_mark(range, new_text, selected);
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.last_layout.as_ref()?;
        let range = self.edit.range_from_utf16(&range_utf16);
        let (start, end) = (self.shown_offset(range.start), self.shown_offset(range.end));
        Some(Bounds::from_corners(
            point(
                bounds.left() + layout.x_for_index(start) - self.scroll_x,
                bounds.top(),
            ),
            point(
                bounds.left() + layout.x_for_index(end) - self.scroll_x,
                bounds.bottom(),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let local = self.last_bounds?.localize(&point)?;
        let layout = self.last_layout.as_ref()?;
        let index = self.text_offset(layout.closest_index_for_x(local.x + self.scroll_x));
        Some(self.edit.to_utf16(index))
    }
}

/// Maps a byte offset in a text to the same place in a row of bullets, one per character.
///
/// # Arguments
/// * `text` - The text.
/// * `offset` - Byte offset in the text.
///
/// # Returns
/// The byte offset in the bullets.
fn bullet_offset(text: &str, offset: usize) -> usize {
    text.get(..offset.min(text.len()))
        .map_or(0, |head| head.chars().count())
        * BULLET.len()
}

/// Maps a byte offset in a row of bullets back to the text they hide.
///
/// # Arguments
/// * `text` - The text.
/// * `shown` - Byte offset in the bullets.
///
/// # Returns
/// The byte offset in the text.
fn text_offset_of_bullet(text: &str, shown: usize) -> usize {
    text.char_indices()
        .nth(shown / BULLET.len())
        .map_or(text.len(), |(index, _)| index)
}

/// Counts the bytes of the first UTF-16 units of a string.
///
/// # Arguments
/// * `text` - The string.
/// * `units` - Number of UTF-16 code units.
///
/// # Returns
/// The byte length of that prefix.
fn utf16_prefix_bytes(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (index, ch) in text.char_indices() {
        if seen >= units {
            return index;
        }
        seen += ch.len_utf16();
    }
    text.len()
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let focused = self.focus.is_focused(window);
        let border = if self.invalid {
            theme.status.error
        } else if focused {
            theme.accent
        } else {
            theme.border.normal
        };
        let ring = if self.invalid {
            vec![BoxShadow {
                color: theme.status.error.with_alpha(INVALID_RING_ALPHA).hsla(),
                offset: point(px(0.0), px(0.0)),
                blur_radius: px(0.0),
                spread_radius: px(metric::FOCUS_RING),
                inset: false,
            }]
        } else {
            focus_ring(theme)
        };
        div()
            .id("text-input")
            .role(Role::TextInput)
            .aria_label(self.placeholder.clone())
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::show_character_palette))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .flex()
            .items_center()
            .w_full()
            .h(px(metric::CONTROL_MD))
            .px(px(spacing::S8))
            .rounded(px(radius::CONTROL))
            .bg(theme.background.hsla())
            .border_1()
            .border_color(border.hsla())
            .when(focused, |el| el.shadow(ring))
            .when(self.mono, |el| el.font_family(terminal_font::FAMILY))
            .text_size(px(font_size::BASE))
            .text_color(theme.text.primary.hsla())
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .child(TextElement { input: cx.entity() }),
            )
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct TextPrepaint {
    line: ShapedLine,
    scroll_x: Pixels,
    caret: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<TextPrepaint>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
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
        style.size.height = window.line_height().into();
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
        let theme = cx.theme().clone();
        let input = self.input.read(cx);
        let edit = &input.edit;
        let style = window.text_style();
        let empty = edit.text().is_empty();
        let (content, color) = if empty {
            (input.placeholder.clone(), theme.text.tertiary.hsla())
        } else if input.masked {
            (
                SharedString::from(BULLET.repeat(edit.text().chars().count())),
                style.color,
            )
        } else {
            (SharedString::from(edit.text().to_string()), style.color)
        };
        let base = TextRun {
            len: content.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match edit
            .marked()
            .filter(|_| !empty)
            .map(|marked| input.shown_offset(marked.start)..input.shown_offset(marked.end))
        {
            Some(marked) => [
                TextRun {
                    len: marked.start,
                    ..base.clone()
                },
                TextRun {
                    len: marked.end - marked.start,
                    underline: Some(UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..base.clone()
                },
                TextRun {
                    len: content.len() - marked.end,
                    ..base
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect::<Vec<_>>(),
            None => vec![base],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(content, font_size, &runs, None);
        let caret_offset = if empty {
            0
        } else {
            input.shown_offset(edit.cursor())
        };
        let caret_x = line.x_for_index(caret_offset);
        let width = bounds.size.width - px(CARET_WIDTH);
        let mut scroll_x = input.scroll_x;
        if caret_x - scroll_x > width {
            scroll_x = caret_x - width;
        } else if caret_x < scroll_x {
            scroll_x = caret_x;
        }
        let max_scroll = (line.width - width).max(px(0.0));
        scroll_x = scroll_x.min(max_scroll).max(px(0.0));
        let selection_range = edit.selection();
        let selection_range =
            input.shown_offset(selection_range.start)..input.shown_offset(selection_range.end);
        let (selection, caret) = if selection_range.is_empty() || empty {
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(bounds.left() + caret_x - scroll_x, bounds.top()),
                        size(px(CARET_WIDTH), bounds.size.height),
                    ),
                    theme.accent.hsla(),
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(
                            bounds.left() + line.x_for_index(selection_range.start) - scroll_x,
                            bounds.top(),
                        ),
                        point(
                            bounds.left() + line.x_for_index(selection_range.end) - scroll_x,
                            bounds.bottom(),
                        ),
                    ),
                    theme.selection.hsla(),
                )),
                None,
            )
        };
        Some(TextPrepaint {
            line,
            scroll_x,
            caret,
            selection,
        })
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(state) = prepaint.take() else {
            return;
        };
        let focus = self.input.read(cx).focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        if let Some(selection) = state.selection {
            window.paint_quad(selection);
        }
        let origin = point(bounds.left() - state.scroll_x, bounds.top());
        let line_height = window.line_height();
        state
            .line
            .paint(origin, line_height, TextAlign::Left, None, window, cx)
            .ok();
        if focus.is_focused(window)
            && let Some(caret) = state.caret
        {
            window.paint_quad(caret);
        }
        let scroll_x = state.scroll_x;
        let line = state.line;
        self.input.update(cx, |input, _| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
            input.scroll_x = scroll_x;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masked_offsets_map_characters_to_bullets_and_back() {
        let text = "añb🙂";
        assert_eq!(bullet_offset(text, 0), 0);
        assert_eq!(bullet_offset(text, 1), BULLET.len());
        assert_eq!(bullet_offset(text, 3), 2 * BULLET.len());
        assert_eq!(bullet_offset(text, text.len()), 4 * BULLET.len());
        assert_eq!(bullet_offset(text, 2), 0);
        assert_eq!(text_offset_of_bullet(text, 0), 0);
        assert_eq!(text_offset_of_bullet(text, 2 * BULLET.len()), 3);
        assert_eq!(text_offset_of_bullet(text, 3 * BULLET.len()), 4);
        assert_eq!(text_offset_of_bullet(text, 9 * BULLET.len()), text.len());
    }
}
