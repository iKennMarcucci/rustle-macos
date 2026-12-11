use gpui::Keystroke;
use rustle_term::{Key, Modifiers, NamedKey};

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
}
