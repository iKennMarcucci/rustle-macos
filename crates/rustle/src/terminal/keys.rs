use gpui::Keystroke;
use rustle_editor::Motion;
use rustle_term::{Key, Modifiers, NamedKey};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKey {
    Enter,
    Newline,
    Delete(Motion),
    Move(Motion, bool),
    Up(bool),
    Down(bool),
    Clear,
    Interrupt,
    EndOfInput,
    ClearScreen,
    Collapse,
    Search(bool),
    Page(bool),
    Complete,
    Ignore,
}

/// Converts GPUI modifiers to terminal modifiers.
///
/// # Arguments
/// * `modifiers` - The GPUI modifier state.
///
/// # Returns
/// Shift, Option, Control and Command flags.
pub fn modifiers(modifiers: &gpui::Modifiers) -> Modifiers {
    Modifiers {
        shift: modifiers.shift,
        alt: modifiers.alt,
        control: modifiers.control,
        command: modifiers.platform,
    }
}

/// Maps a GPUI key name to a terminal named key.
///
/// # Arguments
/// * `key` - The GPUI key name, such as `pageup` or `f5`.
///
/// # Returns
/// The named key, or `None` for printable keys.
fn named_key(key: &str) -> Option<NamedKey> {
    let named = match key {
        "enter" => NamedKey::Enter,
        "tab" => NamedKey::Tab,
        "backspace" => NamedKey::Backspace,
        "escape" => NamedKey::Escape,
        "up" => NamedKey::Up,
        "down" => NamedKey::Down,
        "left" => NamedKey::Left,
        "right" => NamedKey::Right,
        "home" => NamedKey::Home,
        "end" => NamedKey::End,
        "pageup" => NamedKey::PageUp,
        "pagedown" => NamedKey::PageDown,
        "insert" => NamedKey::Insert,
        "delete" => NamedKey::Delete,
        other => {
            let number = other.strip_prefix('f')?.parse::<u8>().ok()?;
            NamedKey::Function(number)
        }
    };
    Some(named)
}

/// Picks the keystrokes the terminal encodes itself instead of leaving them to the IME.
///
/// # Arguments
/// * `keystroke` - The key that went down.
///
/// # Returns
/// The terminal key and modifiers, or `None` when the text input path should handle it.
pub fn terminal_key(keystroke: &Keystroke) -> Option<(Key, Modifiers)> {
    let held = modifiers(&keystroke.modifiers);
    if let Some(named) = named_key(&keystroke.key) {
        return Some((Key::Named(named), held));
    }
    if !keystroke.modifiers.control || keystroke.modifiers.platform {
        return None;
    }
    let character = match keystroke.key.as_str() {
        "space" => ' ',
        key => {
            let mut chars = key.chars();
            let first = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            first
        }
    };
    Some((Key::Char(character), held))
}

/// Maps a key to a command editor action; printable text is left to the input method.
///
/// # Arguments
/// * `keystroke` - The key that went down.
///
/// # Returns
/// The action, or `None` for keys that type text.
pub fn editor_key(keystroke: &Keystroke) -> Option<EditKey> {
    let held = &keystroke.modifiers;
    let shift = held.shift;
    if held.control && !held.platform && !held.alt {
        return control_key(keystroke.key.as_str());
    }
    let word = held.alt;
    let line = held.platform;
    let key = match keystroke.key.as_str() {
        "enter" if shift || word => EditKey::Newline,
        "enter" if line => EditKey::Ignore,
        "enter" => EditKey::Enter,
        "backspace" if line => EditKey::Delete(Motion::LineStart),
        "backspace" if word => EditKey::Delete(Motion::WordLeft),
        "backspace" => EditKey::Delete(Motion::Left),
        "delete" if line => EditKey::Delete(Motion::LineEnd),
        "delete" if word => EditKey::Delete(Motion::WordRight),
        "delete" => EditKey::Delete(Motion::Right),
        "left" if line => EditKey::Move(Motion::LineStart, shift),
        "left" if word => EditKey::Move(Motion::WordLeft, shift),
        "left" => EditKey::Move(Motion::Left, shift),
        "right" if line => EditKey::Move(Motion::LineEnd, shift),
        "right" if word => EditKey::Move(Motion::WordRight, shift),
        "right" => EditKey::Move(Motion::Right, shift),
        "up" if line => EditKey::Move(Motion::Start, shift),
        "up" => EditKey::Up(shift),
        "down" if line => EditKey::Move(Motion::End, shift),
        "down" => EditKey::Down(shift),
        "home" => EditKey::Move(Motion::LineStart, shift),
        "end" => EditKey::Move(Motion::LineEnd, shift),
        "pageup" => EditKey::Page(true),
        "pagedown" => EditKey::Page(false),
        "escape" => EditKey::Collapse,
        "tab" if !shift => EditKey::Complete,
        "tab" | "insert" => EditKey::Ignore,
        other if named_key(other).is_some() => EditKey::Ignore,
        _ => return None,
    };
    Some(key)
}

/// Maps a ⌃ combination to the editing action shells use it for.
///
/// # Arguments
/// * `key` - The GPUI key name.
///
/// # Returns
/// The action; unknown combinations are swallowed.
fn control_key(key: &str) -> Option<EditKey> {
    let action = match key {
        "a" => EditKey::Move(Motion::LineStart, false),
        "e" => EditKey::Move(Motion::LineEnd, false),
        "b" => EditKey::Move(Motion::Left, false),
        "f" => EditKey::Move(Motion::Right, false),
        "p" => EditKey::Up(false),
        "n" => EditKey::Down(false),
        "h" => EditKey::Delete(Motion::Left),
        "w" => EditKey::Delete(Motion::WordLeft),
        "k" => EditKey::Delete(Motion::LineEnd),
        "u" => EditKey::Clear,
        "c" => EditKey::Interrupt,
        "g" => EditKey::Collapse,
        "r" => EditKey::Search(true),
        "s" => EditKey::Search(false),
        "d" => EditKey::EndOfInput,
        "l" => EditKey::ClearScreen,
        "enter" => EditKey::Newline,
        _ => EditKey::Ignore,
    };
    Some(action)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keystroke(text: &'static str) -> Keystroke {
        Keystroke::parse(text).unwrap_or_else(|_| Keystroke::default())
    }

    #[test]
    fn named_and_control_keys_are_encoded_by_the_terminal() {
        assert_eq!(
            terminal_key(&keystroke("enter")).map(|(key, _)| key),
            Some(Key::Named(NamedKey::Enter))
        );
        assert_eq!(
            terminal_key(&keystroke("f12")).map(|(key, _)| key),
            Some(Key::Named(NamedKey::Function(12)))
        );
        assert_eq!(
            terminal_key(&keystroke("ctrl-c")).map(|(key, _)| key),
            Some(Key::Char('c'))
        );
        assert_eq!(
            terminal_key(&keystroke("ctrl-space")).map(|(key, _)| key),
            Some(Key::Char(' '))
        );
        let (_, held) =
            terminal_key(&keystroke("alt-left")).unwrap_or((Key::Char('x'), Modifiers::default()));
        assert!(held.alt);
    }

    #[test]
    fn printable_and_command_keys_are_left_to_text_input_and_bindings() {
        assert!(terminal_key(&keystroke("a")).is_none());
        assert!(terminal_key(&keystroke("shift-a")).is_none());
        assert!(terminal_key(&keystroke("alt-e")).is_none());
        assert!(terminal_key(&keystroke("cmd-c")).is_none());
        assert!(terminal_key(&keystroke("ctrl-cmd-f")).is_none());
    }

    #[test]
    fn editor_keys_follow_macos_and_shell_conventions() {
        let key = |text: &'static str| editor_key(&keystroke(text));
        assert_eq!(key("enter"), Some(EditKey::Enter));
        assert_eq!(key("shift-enter"), Some(EditKey::Newline));
        assert_eq!(
            key("alt-backspace"),
            Some(EditKey::Delete(Motion::WordLeft))
        );
        assert_eq!(
            key("cmd-backspace"),
            Some(EditKey::Delete(Motion::LineStart))
        );
        assert_eq!(key("shift-left"), Some(EditKey::Move(Motion::Left, true)));
        assert_eq!(
            key("alt-shift-right"),
            Some(EditKey::Move(Motion::WordRight, true))
        );
        assert_eq!(
            key("cmd-left"),
            Some(EditKey::Move(Motion::LineStart, false))
        );
        assert_eq!(key("cmd-up"), Some(EditKey::Move(Motion::Start, false)));
        assert_eq!(key("shift-down"), Some(EditKey::Down(true)));
        assert_eq!(key("ctrl-a"), Some(EditKey::Move(Motion::LineStart, false)));
        assert_eq!(key("ctrl-k"), Some(EditKey::Delete(Motion::LineEnd)));
        assert_eq!(key("ctrl-c"), Some(EditKey::Interrupt));
        assert_eq!(key("ctrl-g"), Some(EditKey::Collapse));
        assert_eq!(key("ctrl-s"), Some(EditKey::Search(false)));
        assert_eq!(key("ctrl-u"), Some(EditKey::Clear));
        assert_eq!(key("ctrl-d"), Some(EditKey::EndOfInput));
        assert_eq!(key("ctrl-l"), Some(EditKey::ClearScreen));
        assert_eq!(key("ctrl-r"), Some(EditKey::Search(true)));
        assert_eq!(key("ctrl-t"), Some(EditKey::Ignore));
        assert_eq!(key("tab"), Some(EditKey::Complete));
        assert_eq!(key("shift-tab"), Some(EditKey::Ignore));
        assert_eq!(key("f5"), Some(EditKey::Ignore));
        assert_eq!(key("escape"), Some(EditKey::Collapse));
        assert_eq!(key("a"), None);
        assert_eq!(key("shift-a"), None);
        assert_eq!(key("alt-e"), None);
        assert_eq!(key("cmd-c"), None);
    }
}
