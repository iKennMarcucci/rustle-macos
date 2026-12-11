const ESC: u8 = 0x1B;
const DEL: u8 = 0x7F;
const BS: u8 = 0x08;
const X10_LIMIT: u32 = 223;
const UTF8_MOUSE_LIMIT: u32 = 2015;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub alt: bool,
    pub control: bool,
    pub command: bool,
}

impl Modifiers {
    /// Computes the xterm modifier parameter.
    ///
    /// # Returns
    /// `1 + shift + 2·alt + 4·control`, or `None` when no modifier applies.
    fn parameter(self) -> Option<u8> {
        let value = u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.control);
        (value > 0).then_some(value + 1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedKey {
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    Function(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Named(NamedKey),
    Char(char),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyModes {
    pub app_cursor: bool,
    pub line_feed_new_line: bool,
}

/// Encodes a key press the way xterm does in its default (legacy) mode.
///
/// # Arguments
/// * `key` - The key that went down.
/// * `modifiers` - Modifiers held with it.
/// * `modes` - Terminal modes that change the encoding.
///
/// # Returns
/// The bytes for the program, or `None` when the key produces no input.
pub fn encode_key(key: Key, modifiers: Modifiers, modes: KeyModes) -> Option<Vec<u8>> {
    match key {
        Key::Named(named) => encode_named(named, modifiers, modes),
        Key::Char(character) => encode_char(character, modifiers),
    }
}

/// Encodes a non-printable key.
///
/// # Arguments
/// * `key` - The named key.
/// * `modifiers` - Modifiers held with it.
/// * `modes` - Terminal modes that change the encoding.
///
/// # Returns
/// The bytes for the program, or `None` when the key produces no input.
fn encode_named(key: NamedKey, modifiers: Modifiers, modes: KeyModes) -> Option<Vec<u8>> {
    if modifiers.command {
        return encode_command_key(key);
    }
    let alt_prefixed = |bytes: &[u8]| {
        let mut output = if modifiers.alt { vec![ESC] } else { Vec::new() };
        output.extend_from_slice(bytes);
        Some(output)
    };
    match key {
        NamedKey::Enter if modes.line_feed_new_line => alt_prefixed(b"\r\n"),
        NamedKey::Enter => alt_prefixed(b"\r"),
        NamedKey::Tab if modifiers.shift => Some(b"\x1b[Z".to_vec()),
        NamedKey::Tab => alt_prefixed(b"\t"),
        NamedKey::Backspace if modifiers.control => alt_prefixed(&[BS]),
        NamedKey::Backspace => alt_prefixed(&[DEL]),
        NamedKey::Escape => alt_prefixed(&[ESC]),
        NamedKey::Left if modifiers.alt && !modifiers.shift && !modifiers.control => {
            Some(b"\x1bb".to_vec())
        }
        NamedKey::Right if modifiers.alt && !modifiers.shift && !modifiers.control => {
            Some(b"\x1bf".to_vec())
        }
        NamedKey::Up => Some(cursor_key(b'A', modifiers, modes)),
        NamedKey::Down => Some(cursor_key(b'B', modifiers, modes)),
        NamedKey::Right => Some(cursor_key(b'C', modifiers, modes)),
        NamedKey::Left => Some(cursor_key(b'D', modifiers, modes)),
        NamedKey::Home => Some(cursor_key(b'H', modifiers, modes)),
        NamedKey::End => Some(cursor_key(b'F', modifiers, modes)),
        NamedKey::Insert => Some(tilde_key(2, modifiers)),
        NamedKey::Delete => Some(tilde_key(3, modifiers)),
        NamedKey::PageUp => Some(tilde_key(5, modifiers)),
        NamedKey::PageDown => Some(tilde_key(6, modifiers)),
        NamedKey::Function(number) => function_key(number, modifiers),
    }
}

/// Maps ⌘ editing shortcuts to the readline keys macOS users expect.
///
/// # Arguments
/// * `key` - The named key pressed with ⌘.
///
/// # Returns
/// `^A`, `^E` or `^U`, or `None` for other keys.
fn encode_command_key(key: NamedKey) -> Option<Vec<u8>> {
    match key {
        NamedKey::Left => Some(vec![0x01]),
        NamedKey::Right => Some(vec![0x05]),
        NamedKey::Backspace => Some(vec![0x15]),
        _ => None,
    }
}

/// Encodes an arrow, Home or End key.
///
/// # Arguments
/// * `letter` - The final byte (`A`–`D`, `H`, `F`).
/// * `modifiers` - Modifiers held with it.
/// * `modes` - Terminal modes; application cursor mode switches to SS3.
///
/// # Returns
/// The escape sequence.
fn cursor_key(letter: u8, modifiers: Modifiers, modes: KeyModes) -> Vec<u8> {
    match modifiers.parameter() {
        Some(parameter) => format!("\x1b[1;{parameter}{}", char::from(letter)).into_bytes(),
        None if modes.app_cursor => vec![ESC, b'O', letter],
        None => vec![ESC, b'[', letter],
    }
}

/// Encodes a `CSI n ~` key.
///
/// # Arguments
/// * `number` - The key number.
/// * `modifiers` - Modifiers held with it.
///
/// # Returns
/// The escape sequence.
fn tilde_key(number: u8, modifiers: Modifiers) -> Vec<u8> {
    match modifiers.parameter() {
        Some(parameter) => format!("\x1b[{number};{parameter}~").into_bytes(),
        None => format!("\x1b[{number}~").into_bytes(),
    }
}

/// Encodes F1–F20.
///
/// # Arguments
/// * `number` - The function key number, starting at 1.
/// * `modifiers` - Modifiers held with it.
///
/// # Returns
/// The escape sequence, or `None` above F20.
fn function_key(number: u8, modifiers: Modifiers) -> Option<Vec<u8>> {
    const TILDE_CODES: [u8; 16] = [
        15, 17, 18, 19, 20, 21, 23, 24, 25, 26, 28, 29, 31, 32, 33, 34,
    ];
    match number {
        1..=4 => {
            let letter = char::from(b'P' + number - 1);
            Some(match modifiers.parameter() {
                Some(parameter) => format!("\x1b[1;{parameter}{letter}").into_bytes(),
                None => format!("\x1bO{letter}").into_bytes(),
            })
        }
        5..=20 => Some(tilde_key(TILDE_CODES[usize::from(number - 5)], modifiers)),
        _ => None,
    }
}

/// Encodes a printable key pressed with Control (and optionally Option).
///
/// # Arguments
/// * `character` - The base character of the key.
/// * `modifiers` - Modifiers held with it.
///
/// # Returns
/// The control byte, ESC-prefixed with Option, or `None` without Control.
fn encode_char(character: char, modifiers: Modifiers) -> Option<Vec<u8>> {
    if !modifiers.control || modifiers.command {
        return None;
    }
    let byte = control_byte(character)?;
    Some(if modifiers.alt {
        vec![ESC, byte]
    } else {
        vec![byte]
    })
}

/// Maps a character to its C0 control code.
///
/// # Arguments
/// * `character` - The character typed with Control.
///
/// # Returns
/// The control byte, or `None` when the character has none.
fn control_byte(character: char) -> Option<u8> {
    let lower = character.to_ascii_lowercase();
    match lower {
        'a'..='z' => Some(lower as u8 - b'a' + 1),
        '@' | ' ' | '2' | '`' => Some(0),
        '[' | '3' | '{' => Some(ESC),
        '\\' | '4' | '|' => Some(0x1C),
        ']' | '5' | '}' => Some(0x1D),
        '^' | '6' | '~' => Some(0x1E),
        '_' | '7' | '/' | '-' => Some(0x1F),
        '8' | '?' => Some(DEL),
        _ => None,
    }
}

/// Encodes pasted text for the program.
///
/// # Arguments
/// * `text` - The clipboard text.
/// * `bracketed` - Whether the program enabled bracketed paste (mode 2004).
///
/// # Returns
/// Bracketed text without ESC bytes, or text with newlines turned into carriage returns.
pub fn encode_paste(text: &str, bracketed: bool) -> Vec<u8> {
    if bracketed {
        let mut output = b"\x1b[200~".to_vec();
        output.extend(text.bytes().filter(|byte| *byte != ESC));
        output.extend_from_slice(b"\x1b[201~");
        output
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

/// Encodes a focus change report (mode 1004).
///
/// # Arguments
/// * `focused` - Whether the pane gained focus.
///
/// # Returns
/// `CSI I` or `CSI O`.
pub fn encode_focus(focused: bool) -> Vec<u8> {
    if focused {
        b"\x1b[I".to_vec()
    } else {
        b"\x1b[O".to_vec()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    Motion,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MouseModes {
    pub click: bool,
    pub drag: bool,
    pub motion: bool,
    pub sgr: bool,
    pub utf8: bool,
}

impl MouseModes {
    /// Tells whether the program asked for any mouse reporting.
    ///
    /// # Returns
    /// True when clicks, drags or motion are reported.
    pub fn any(self) -> bool {
        self.click || self.drag || self.motion
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseEvent {
    pub action: MouseAction,
    pub button: Option<MouseButton>,
    pub modifiers: Modifiers,
    pub column: u32,
    pub row: u32,
}

/// Encodes a mouse event for a program that enabled mouse reporting.
///
/// # Arguments
/// * `event` - The event in zero-based cell coordinates.
/// * `modes` - The reporting modes the program enabled.
///
/// # Returns
/// The report, or `None` when the modes do not ask for this event.
pub fn encode_mouse(event: MouseEvent, modes: MouseModes) -> Option<Vec<u8>> {
    let reported = match (event.action, event.button) {
        (MouseAction::Motion, Some(_)) => modes.drag || modes.motion,
        (MouseAction::Motion, None) => modes.motion,
        (_, None) => false,
        _ => modes.any(),
    };
    if !reported {
        return None;
    }
    let mut code = match event.button {
        Some(MouseButton::Left) => 0,
        Some(MouseButton::Middle) => 1,
        Some(MouseButton::Right) => 2,
        Some(MouseButton::WheelUp) => 64,
        Some(MouseButton::WheelDown) => 65,
        Some(MouseButton::WheelLeft) => 66,
        Some(MouseButton::WheelRight) => 67,
        None => 3,
    };
    if event.action == MouseAction::Motion {
        code += 32;
    }
    code += 4 * u32::from(event.modifiers.shift)
        + 8 * u32::from(event.modifiers.alt)
        + 16 * u32::from(event.modifiers.control);
    let (column, row) = (event.column + 1, event.row + 1);
    if modes.sgr {
        let suffix = if event.action == MouseAction::Release {
            'm'
        } else {
            'M'
        };
        return Some(format!("\x1b[<{code};{column};{row}{suffix}").into_bytes());
    }
    if event.action == MouseAction::Release
        && event
            .button
            .is_some_and(|button| button as u8 <= MouseButton::Right as u8)
    {
        code = (code & !0b11) | 3;
    }
    legacy_mouse(code, column, row, modes.utf8)
}

/// Encodes a mouse report in the X10 / UTF-8 byte format.
///
/// # Arguments
/// * `code` - The button and modifier code.
/// * `column` - One-based column.
/// * `row` - One-based row.
/// * `utf8` - Whether coordinates may use UTF-8 (mode 1005).
///
/// # Returns
/// The report, or `None` when a coordinate cannot be encoded.
fn legacy_mouse(code: u32, column: u32, row: u32, utf8: bool) -> Option<Vec<u8>> {
    let limit = if utf8 { UTF8_MOUSE_LIMIT } else { X10_LIMIT };
    if column > limit || row > limit {
        return None;
    }
    let mut output = b"\x1b[M".to_vec();
    for value in [code, column, row] {
        let encoded = value + 32;
        if utf8 {
            let mut buffer = [0u8; 4];
            output.extend_from_slice(char::from_u32(encoded)?.encode_utf8(&mut buffer).as_bytes());
        } else {
            output.push(u8::try_from(encoded).ok()?);
        }
    }
    Some(output)
}

/// Encodes wheel motion as arrow keys for alternate-screen programs without mouse reporting.
///
/// # Arguments
/// * `lines` - Lines to scroll; positive scrolls up.
/// * `app_cursor` - Whether application cursor mode is set.
///
/// # Returns
/// One arrow key per line.
pub fn encode_alternate_scroll(lines: i32, app_cursor: bool) -> Vec<u8> {
    let letter = if lines > 0 { b'A' } else { b'B' };
    let prefix = if app_cursor { b'O' } else { b'[' };
    (0..lines.unsigned_abs())
        .flat_map(|_| [ESC, prefix, letter])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers {
        shift: false,
        alt: false,
        control: false,
        command: false,
    };
    const CTRL: Modifiers = Modifiers {
        shift: false,
        alt: false,
        control: true,
        command: false,
    };
    const ALT: Modifiers = Modifiers {
        shift: false,
        alt: true,
        control: false,
        command: false,
    };
    const SHIFT: Modifiers = Modifiers {
        shift: true,
        alt: false,
        control: false,
        command: false,
    };
    const CMD: Modifiers = Modifiers {
        shift: false,
        alt: false,
        control: false,
        command: true,
    };

    fn key(key: Key, modifiers: Modifiers) -> Option<Vec<u8>> {
        encode_key(key, modifiers, KeyModes::default())
    }

    #[test]
    fn cursor_keys_follow_application_mode_and_modifiers() {
        let app = KeyModes {
            app_cursor: true,
            line_feed_new_line: false,
        };
        assert_eq!(key(Key::Named(NamedKey::Up), NONE).unwrap(), b"\x1b[A");
        assert_eq!(
            encode_key(Key::Named(NamedKey::Up), NONE, app).unwrap(),
            b"\x1bOA"
        );
        assert_eq!(key(Key::Named(NamedKey::Left), CTRL).unwrap(), b"\x1b[1;5D");
        assert_eq!(key(Key::Named(NamedKey::End), SHIFT).unwrap(), b"\x1b[1;2F");
        assert_eq!(key(Key::Named(NamedKey::Left), ALT).unwrap(), b"\x1bb");
        assert_eq!(key(Key::Named(NamedKey::Right), ALT).unwrap(), b"\x1bf");
        assert_eq!(key(Key::Named(NamedKey::Left), CMD).unwrap(), [0x01]);
        assert_eq!(key(Key::Named(NamedKey::Backspace), CMD).unwrap(), [0x15]);
    }

    #[test]
    fn editing_and_function_keys() {
        assert_eq!(key(Key::Named(NamedKey::Enter), NONE).unwrap(), b"\r");
        let lnm = KeyModes {
            app_cursor: false,
            line_feed_new_line: true,
        };
        assert_eq!(
            encode_key(Key::Named(NamedKey::Enter), NONE, lnm).unwrap(),
            b"\r\n"
        );
        assert_eq!(key(Key::Named(NamedKey::Tab), SHIFT).unwrap(), b"\x1b[Z");
        assert_eq!(key(Key::Named(NamedKey::Backspace), NONE).unwrap(), [DEL]);
        assert_eq!(key(Key::Named(NamedKey::Backspace), CTRL).unwrap(), [BS]);
        assert_eq!(
            key(Key::Named(NamedKey::Backspace), ALT).unwrap(),
            [ESC, DEL]
        );
        assert_eq!(key(Key::Named(NamedKey::Delete), NONE).unwrap(), b"\x1b[3~");
        assert_eq!(
            key(Key::Named(NamedKey::PageUp), CTRL).unwrap(),
            b"\x1b[5;5~"
        );
        assert_eq!(
            key(Key::Named(NamedKey::Function(1)), NONE).unwrap(),
            b"\x1bOP"
        );
        assert_eq!(
            key(Key::Named(NamedKey::Function(4)), SHIFT).unwrap(),
            b"\x1b[1;2S"
        );
        assert_eq!(
            key(Key::Named(NamedKey::Function(5)), NONE).unwrap(),
            b"\x1b[15~"
        );
        assert_eq!(
            key(Key::Named(NamedKey::Function(12)), NONE).unwrap(),
            b"\x1b[24~"
        );
        assert_eq!(
            key(Key::Named(NamedKey::Function(20)), NONE).unwrap(),
            b"\x1b[34~"
        );
        assert!(key(Key::Named(NamedKey::Function(21)), NONE).is_none());
    }

    #[test]
    fn control_characters() {
        assert_eq!(key(Key::Char('c'), CTRL).unwrap(), [0x03]);
        assert_eq!(key(Key::Char('C'), CTRL).unwrap(), [0x03]);
        assert_eq!(key(Key::Char(' '), CTRL).unwrap(), [0x00]);
        assert_eq!(key(Key::Char('['), CTRL).unwrap(), [ESC]);
        assert_eq!(key(Key::Char('-'), CTRL).unwrap(), [0x1F]);
        let ctrl_alt = Modifiers { alt: true, ..CTRL };
        assert_eq!(key(Key::Char('x'), ctrl_alt).unwrap(), [ESC, 0x18]);
        assert!(key(Key::Char('x'), NONE).is_none());
        assert!(key(Key::Char('é'), CTRL).is_none());
    }

    #[test]
    fn paste_and_focus() {
        assert_eq!(encode_paste("a\r\nb\nc", false), b"a\rb\rc");
        assert_eq!(
            encode_paste("x\x1b[201~y\n", true),
            b"\x1b[200~x[201~y\n\x1b[201~"
        );
        assert_eq!(encode_focus(true), b"\x1b[I");
        assert_eq!(encode_focus(false), b"\x1b[O");
    }

    #[test]
    fn mouse_reports() {
        let event = |action, button, column, row| MouseEvent {
            action,
            button,
            modifiers: NONE,
            column,
            row,
        };
        let sgr = MouseModes {
            click: true,
            sgr: true,
            ..MouseModes::default()
        };
        let press = event(MouseAction::Press, Some(MouseButton::Left), 4, 9);
        assert_eq!(encode_mouse(press, sgr).unwrap(), b"\x1b[<0;5;10M");
        let release = event(MouseAction::Release, Some(MouseButton::Left), 4, 9);
        assert_eq!(encode_mouse(release, sgr).unwrap(), b"\x1b[<0;5;10m");
        let normal = MouseModes {
            click: true,
            ..MouseModes::default()
        };
        assert_eq!(
            encode_mouse(press, normal).unwrap(),
            [ESC, b'[', b'M', 32, 37, 42]
        );
        assert_eq!(
            encode_mouse(release, normal).unwrap(),
            [ESC, b'[', b'M', 35, 37, 42]
        );
        let drag = event(MouseAction::Motion, Some(MouseButton::Left), 0, 0);
        assert!(encode_mouse(drag, normal).is_none());
        let drag_modes = MouseModes {
            drag: true,
            sgr: true,
            ..MouseModes::default()
        };
        assert_eq!(encode_mouse(drag, drag_modes).unwrap(), b"\x1b[<32;1;1M");
        let hover = event(MouseAction::Motion, None, 0, 0);
        assert!(encode_mouse(hover, drag_modes).is_none());
        let wheel = event(MouseAction::Press, Some(MouseButton::WheelDown), 0, 0);
        assert_eq!(encode_mouse(wheel, sgr).unwrap(), b"\x1b[<65;1;1M");
        let far = event(MouseAction::Press, Some(MouseButton::Left), 300, 0);
        assert!(encode_mouse(far, normal).is_none());
        let utf8 = MouseModes {
            utf8: true,
            ..normal
        };
        assert_eq!(
            encode_mouse(far, utf8).unwrap(),
            "\x1b[M\u{20}\u{14D}\u{21}".as_bytes()
        );
        assert!(encode_mouse(press, MouseModes::default()).is_none());
    }

    #[test]
    fn alternate_scroll_arrows() {
        assert_eq!(encode_alternate_scroll(2, false), b"\x1b[A\x1b[A");
        assert_eq!(encode_alternate_scroll(-1, true), b"\x1bOB");
    }
}
