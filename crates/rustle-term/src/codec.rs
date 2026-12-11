use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};

use crate::blocks::{Block, BlockId, BlockInfo, BlockKind};
use crate::frozen::{FrozenLine, LinkRun, Style, StyleRun};

const MAGIC: &[u8; 4] = b"RSBK";
const VERSION: u8 = 1;
const STYLE_BYTES: usize = 14;

const NAMED: [NamedColor; 29] = [
    NamedColor::Black,
    NamedColor::Red,
    NamedColor::Green,
    NamedColor::Yellow,
    NamedColor::Blue,
    NamedColor::Magenta,
    NamedColor::Cyan,
    NamedColor::White,
    NamedColor::BrightBlack,
    NamedColor::BrightRed,
    NamedColor::BrightGreen,
    NamedColor::BrightYellow,
    NamedColor::BrightBlue,
    NamedColor::BrightMagenta,
    NamedColor::BrightCyan,
    NamedColor::BrightWhite,
    NamedColor::Foreground,
    NamedColor::Background,
    NamedColor::Cursor,
    NamedColor::DimBlack,
    NamedColor::DimRed,
    NamedColor::DimGreen,
    NamedColor::DimYellow,
    NamedColor::DimBlue,
    NamedColor::DimMagenta,
    NamedColor::DimCyan,
    NamedColor::DimWhite,
    NamedColor::BrightForeground,
    NamedColor::DimForeground,
];

const FLAGS: [Flags; 11] = [
    Flags::INVERSE,
    Flags::BOLD,
    Flags::ITALIC,
    Flags::DIM,
    Flags::HIDDEN,
    Flags::STRIKEOUT,
    Flags::UNDERLINE,
    Flags::DOUBLE_UNDERLINE,
    Flags::UNDERCURL,
    Flags::DOTTED_UNDERLINE,
    Flags::DASHED_UNDERLINE,
];

const KINDS: [BlockKind; 3] = [
    BlockKind::Command,
    BlockKind::Background,
    BlockKind::Process,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodecError {
    Magic,
    Version(u8),
    Truncated,
    Invalid(&'static str),
}

impl fmt::Display for CodecError {
    /// Describes the decoding failure.
    ///
    /// # Arguments
    /// * `formatter` - The output.
    ///
    /// # Errors
    /// Returns an error when the output fails.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Magic => write!(formatter, "not a frozen block"),
            Self::Version(version) => {
                write!(formatter, "unsupported frozen block version {version}")
            }
            Self::Truncated => write!(formatter, "frozen block is truncated"),
            Self::Invalid(what) => write!(formatter, "frozen block has an invalid {what}"),
        }
    }
}

impl std::error::Error for CodecError {}

/// Serializes a finished block into the versioned binary format.
///
/// # Arguments
/// * `block` - The block.
///
/// # Returns
/// The encoded bytes.
pub fn encode_block(block: &Block) -> Vec<u8> {
    let mut writer = Writer::default();
    writer.bytes.extend_from_slice(MAGIC);
    writer.bytes.push(VERSION);
    write_info(&mut writer, &block.info);
    let mut styles = Table::default();
    let mut uris = Table::default();
    for line in &block.lines {
        for run in &line.runs {
            styles.index(style_key(&run.style));
        }
        for link in &line.links {
            uris.index(Arc::clone(&link.uri));
        }
    }
    writer.count(styles.items.len());
    for key in &styles.items {
        writer.bytes.extend_from_slice(key);
    }
    writer.count(uris.items.len());
    for uri in &uris.items {
        writer.text(uri);
    }
    writer.count(block.lines.len());
    for line in &block.lines {
        write_line(&mut writer, line, &mut styles, &mut uris);
    }
    writer.bytes
}

/// Reads a block written by `encode_block`.
///
/// # Arguments
/// * `bytes` - The encoded block.
///
/// # Returns
/// The block.
///
/// # Errors
/// Returns `CodecError` for foreign, newer, truncated or inconsistent data.
pub fn decode_block(bytes: &[u8]) -> Result<Block, CodecError> {
    let mut reader = Reader { bytes, position: 0 };
    if reader.take(MAGIC.len())? != MAGIC {
        return Err(CodecError::Magic);
    }
    let version = reader.byte()?;
    if version != VERSION {
        return Err(CodecError::Version(version));
    }
    let info = read_info(&mut reader)?;
    let style_count = reader.count(STYLE_BYTES)?;
    let styles = (0..style_count)
        .map(|_| reader.take(STYLE_BYTES).and_then(parse_style))
        .collect::<Result<Vec<_>, _>>()?;
    let uri_count = reader.count(1)?;
    let uris = (0..uri_count)
        .map(|_| reader.text().map(Arc::<str>::from))
        .collect::<Result<Vec<_>, _>>()?;
    let line_count = reader.count(3)?;
    let lines = (0..line_count)
        .map(|_| read_line(&mut reader, &styles, &uris))
        .collect::<Result<Vec<_>, _>>()?;
    if reader.position != bytes.len() {
        return Err(CodecError::Invalid("length"));
    }
    Ok(Block { info, lines })
}

/// Writes the block header.
///
/// # Arguments
/// * `writer` - The output.
/// * `info` - The header.
fn write_info(writer: &mut Writer, info: &BlockInfo) {
    writer.number(info.id.0);
    let kind = KINDS
        .iter()
        .position(|kind| *kind == info.kind)
        .unwrap_or(0);
    writer.bytes.push(u8::try_from(kind).unwrap_or(0));
    writer.text(&info.command);
    writer.text(&info.cwd);
    match info.exit {
        Some(code) => {
            writer.bytes.push(1);
            writer.number(zigzag(code));
        }
        None => writer.bytes.push(0),
    }
    let started = info.started.duration_since(UNIX_EPOCH).unwrap_or_default();
    writer.number(nanos(started));
    match info.duration {
        Some(duration) => {
            writer.bytes.push(1);
            writer.number(nanos(duration));
        }
        None => writer.bytes.push(0),
    }
}

/// Reads the block header.
///
/// # Arguments
/// * `reader` - The input.
///
/// # Returns
/// The header.
///
/// # Errors
/// Returns `CodecError` for truncated or invalid fields.
fn read_info(reader: &mut Reader<'_>) -> Result<BlockInfo, CodecError> {
    let id = BlockId(reader.number()?);
    let kind = *KINDS
        .get(usize::from(reader.byte()?))
        .ok_or(CodecError::Invalid("kind"))?;
    let command = reader.text()?.to_string();
    let cwd = reader.text()?.to_string();
    let exit = match reader.flag()? {
        true => Some(unzigzag(reader.number()?)?),
        false => None,
    };
    let started = UNIX_EPOCH + Duration::from_nanos(reader.number()?);
    let duration = match reader.flag()? {
        true => Some(Duration::from_nanos(reader.number()?)),
        false => None,
    };
    Ok(BlockInfo {
        id,
        kind,
        command,
        cwd,
        exit,
        started,
        duration,
    })
}

/// Writes one line with its runs and links as table indexes.
///
/// # Arguments
/// * `writer` - The output.
/// * `line` - The line.
/// * `styles` - The style table.
/// * `uris` - The hyperlink table.
fn write_line(
    writer: &mut Writer,
    line: &FrozenLine,
    styles: &mut Table<[u8; STYLE_BYTES]>,
    uris: &mut Table<Arc<str>>,
) {
    writer.bytes.push(u8::from(line.broken));
    writer.text(&line.text);
    writer.count(line.runs.len());
    for run in &line.runs {
        writer.number(u64::from(run.chars));
        writer.count(styles.index(style_key(&run.style)));
    }
    writer.count(line.links.len());
    for link in &line.links {
        writer.number(u64::from(link.start));
        writer.number(u64::from(link.end));
        writer.count(uris.index(Arc::clone(&link.uri)));
    }
}

/// Reads one line and checks that runs and links cover its text.
///
/// # Arguments
/// * `reader` - The input.
/// * `styles` - The decoded style table.
/// * `uris` - The decoded hyperlink table.
///
/// # Returns
/// The line.
///
/// # Errors
/// Returns `CodecError` for truncated data, bad indexes or runs that do not match the text.
fn read_line(
    reader: &mut Reader<'_>,
    styles: &[Style],
    uris: &[Arc<str>],
) -> Result<FrozenLine, CodecError> {
    let broken = reader.flag()?;
    let text = reader.text()?.to_string();
    let chars = u32::try_from(text.chars().count()).map_err(|_| CodecError::Invalid("line"))?;
    let run_count = reader.count(2)?;
    let mut runs = Vec::with_capacity(run_count);
    let mut covered = 0u32;
    for _ in 0..run_count {
        let length = reader.small()?;
        let style = *styles
            .get(reader.index()?)
            .ok_or(CodecError::Invalid("style index"))?;
        covered = covered.saturating_add(length);
        if length == 0 || covered > chars {
            return Err(CodecError::Invalid("style run"));
        }
        runs.push(StyleRun {
            chars: length,
            style,
        });
    }
    if covered != chars {
        return Err(CodecError::Invalid("style run"));
    }
    let link_count = reader.count(3)?;
    let mut links = Vec::with_capacity(link_count);
    for _ in 0..link_count {
        let start = reader.small()?;
        let end = reader.small()?;
        let uri = uris
            .get(reader.index()?)
            .ok_or(CodecError::Invalid("link index"))?;
        if start >= end || end > chars {
            return Err(CodecError::Invalid("link"));
        }
        links.push(LinkRun {
            start,
            end,
            uri: Arc::clone(uri),
        });
    }
    Ok(FrozenLine {
        text,
        runs,
        links,
        broken,
        cells: 0,
        wide: false,
    }
    .measured())
}

/// Encodes a style as a fixed-width record.
///
/// # Arguments
/// * `style` - The style.
///
/// # Returns
/// Foreground, background and underline colors followed by the attribute bits.
fn style_key(style: &Style) -> [u8; STYLE_BYTES] {
    let mut key = [0; STYLE_BYTES];
    key[0..4].copy_from_slice(&color_bytes(Some(style.fg)));
    key[4..8].copy_from_slice(&color_bytes(Some(style.bg)));
    key[8..12].copy_from_slice(&color_bytes(style.underline));
    let bits = FLAGS
        .iter()
        .enumerate()
        .filter(|(_, flag)| style.flags.contains(**flag))
        .fold(0u16, |bits, (index, _)| bits | (1 << index));
    key[12..14].copy_from_slice(&bits.to_le_bytes());
    key
}

/// Decodes a fixed-width style record.
///
/// # Arguments
/// * `bytes` - The record.
///
/// # Returns
/// The style.
///
/// # Errors
/// Returns `CodecError` for unknown colors or attribute bits.
fn parse_style(bytes: &[u8]) -> Result<Style, CodecError> {
    let fg = parse_color(&bytes[0..4])?.ok_or(CodecError::Invalid("color"))?;
    let bg = parse_color(&bytes[4..8])?.ok_or(CodecError::Invalid("color"))?;
    let underline = parse_color(&bytes[8..12])?;
    let bits = u16::from_le_bytes([bytes[12], bytes[13]]);
    if bits >> FLAGS.len() != 0 {
        return Err(CodecError::Invalid("attributes"));
    }
    let flags = FLAGS
        .iter()
        .enumerate()
        .filter(|(index, _)| bits & (1 << index) != 0)
        .fold(Flags::empty(), |flags, (_, flag)| flags | *flag);
    Ok(Style {
        fg,
        bg,
        flags,
        underline,
    })
}

/// Encodes an optional color as a tag and three value bytes.
///
/// # Arguments
/// * `color` - The color, or `None`.
///
/// # Returns
/// The four bytes.
fn color_bytes(color: Option<Color>) -> [u8; 4] {
    match color {
        Some(Color::Named(name)) => {
            let index = NAMED.iter().position(|named| *named == name).unwrap_or(0);
            [0, u8::try_from(index).unwrap_or(0), 0, 0]
        }
        Some(Color::Spec(rgb)) => [1, rgb.r, rgb.g, rgb.b],
        Some(Color::Indexed(index)) => [2, index, 0, 0],
        None => [3, 0, 0, 0],
    }
}

/// Decodes four color bytes.
///
/// # Arguments
/// * `bytes` - The tag and value bytes.
///
/// # Returns
/// The color, or `None` for the absent tag.
///
/// # Errors
/// Returns `CodecError` for an unknown tag or color name.
fn parse_color(bytes: &[u8]) -> Result<Option<Color>, CodecError> {
    match bytes {
        [0, index, 0, 0] => NAMED
            .get(usize::from(*index))
            .map(|name| Some(Color::Named(*name)))
            .ok_or(CodecError::Invalid("color")),
        [1, r, g, b] => Ok(Some(Color::Spec(Rgb {
            r: *r,
            g: *g,
            b: *b,
        }))),
        [2, index, 0, 0] => Ok(Some(Color::Indexed(*index))),
        [3, 0, 0, 0] => Ok(None),
        _ => Err(CodecError::Invalid("color")),
    }
}

/// Converts a duration to whole nanoseconds, saturating.
///
/// # Arguments
/// * `duration` - The duration.
///
/// # Returns
/// Nanoseconds.
fn nanos(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

/// Maps a signed exit code to an unsigned number with small magnitudes kept small.
///
/// # Arguments
/// * `value` - The exit code.
///
/// # Returns
/// The zigzag encoding.
fn zigzag(value: i32) -> u64 {
    u64::from(((value << 1) ^ (value >> 31)).cast_unsigned())
}

/// Reverses `zigzag`.
///
/// # Arguments
/// * `value` - The encoded number.
///
/// # Returns
/// The exit code.
///
/// # Errors
/// Returns `CodecError` when the number does not fit an exit code.
fn unzigzag(value: u64) -> Result<i32, CodecError> {
    let value = u32::try_from(value).map_err(|_| CodecError::Invalid("exit code"))?;
    Ok(((value >> 1) as i32) ^ -((value & 1) as i32))
}

struct Table<K> {
    items: Vec<K>,
    positions: HashMap<K, usize>,
}

impl<K> Default for Table<K> {
    /// Creates an empty table.
    ///
    /// # Returns
    /// The table.
    fn default() -> Self {
        Self {
            items: Vec::new(),
            positions: HashMap::new(),
        }
    }
}

impl<K: Clone + Eq + std::hash::Hash> Table<K> {
    /// Returns the index of an item, adding it when new.
    ///
    /// # Arguments
    /// * `item` - The item.
    ///
    /// # Returns
    /// Its position in the table.
    fn index(&mut self, item: K) -> usize {
        let next = self.items.len();
        *self.positions.entry(item.clone()).or_insert_with(|| {
            self.items.push(item);
            next
        })
    }
}

#[derive(Default)]
struct Writer {
    bytes: Vec<u8>,
}

impl Writer {
    /// Appends an unsigned LEB128 number.
    ///
    /// # Arguments
    /// * `value` - The number.
    fn number(&mut self, mut value: u64) {
        while value >= 0x80 {
            self.bytes.push((value as u8) | 0x80);
            value >>= 7;
        }
        self.bytes.push(value as u8);
    }

    /// Appends a length or index.
    ///
    /// # Arguments
    /// * `value` - The count.
    fn count(&mut self, value: usize) {
        self.number(u64::try_from(value).unwrap_or(u64::MAX));
    }

    /// Appends a length-prefixed UTF-8 string.
    ///
    /// # Arguments
    /// * `text` - The string.
    fn text(&mut self, text: &str) {
        self.count(text.len());
        self.bytes.extend_from_slice(text.as_bytes());
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    /// Reads a fixed number of bytes.
    ///
    /// # Arguments
    /// * `length` - How many bytes.
    ///
    /// # Returns
    /// The bytes.
    ///
    /// # Errors
    /// Returns `CodecError::Truncated` past the end.
    fn take(&mut self, length: usize) -> Result<&'a [u8], CodecError> {
        let end = self
            .position
            .checked_add(length)
            .filter(|end| *end <= self.bytes.len())
            .ok_or(CodecError::Truncated)?;
        let slice = &self.bytes[self.position..end];
        self.position = end;
        Ok(slice)
    }

    /// Reads one byte.
    ///
    /// # Returns
    /// The byte.
    ///
    /// # Errors
    /// Returns `CodecError::Truncated` past the end.
    fn byte(&mut self) -> Result<u8, CodecError> {
        self.take(1).map(|bytes| bytes[0])
    }

    /// Reads a boolean byte.
    ///
    /// # Returns
    /// The flag.
    ///
    /// # Errors
    /// Returns `CodecError` for truncation or a byte other than 0 and 1.
    fn flag(&mut self) -> Result<bool, CodecError> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(CodecError::Invalid("flag")),
        }
    }

    /// Reads an unsigned LEB128 number.
    ///
    /// # Returns
    /// The number.
    ///
    /// # Errors
    /// Returns `CodecError` for truncation or more than 64 bits.
    fn number(&mut self) -> Result<u64, CodecError> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            let bits = u64::from(byte & 0x7f);
            if shift == 63 && bits > 1 {
                break;
            }
            value |= bits << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(CodecError::Invalid("number"))
    }

    /// Reads a number that must fit 32 bits.
    ///
    /// # Returns
    /// The number.
    ///
    /// # Errors
    /// Returns `CodecError` for truncation or a larger value.
    fn small(&mut self) -> Result<u32, CodecError> {
        u32::try_from(self.number()?).map_err(|_| CodecError::Invalid("number"))
    }

    /// Reads a table index.
    ///
    /// # Returns
    /// The index.
    ///
    /// # Errors
    /// Returns `CodecError` for truncation or a value beyond the address space.
    fn index(&mut self) -> Result<usize, CodecError> {
        usize::try_from(self.number()?).map_err(|_| CodecError::Invalid("number"))
    }

    /// Reads an element count that the remaining bytes can hold.
    ///
    /// # Arguments
    /// * `minimum` - Smallest encoded size of one element.
    ///
    /// # Returns
    /// The count.
    ///
    /// # Errors
    /// Returns `CodecError::Truncated` when the count cannot fit in the remaining bytes.
    fn count(&mut self, minimum: usize) -> Result<usize, CodecError> {
        let count = self.index()?;
        let remaining = self.bytes.len() - self.position;
        if count.saturating_mul(minimum) > remaining {
            return Err(CodecError::Truncated);
        }
        Ok(count)
    }

    /// Reads a length-prefixed UTF-8 string.
    ///
    /// # Returns
    /// The string.
    ///
    /// # Errors
    /// Returns `CodecError` for truncation or invalid UTF-8.
    fn text(&mut self) -> Result<&'a str, CodecError> {
        let length = self.count(1)?;
        std::str::from_utf8(self.take(length)?).map_err(|_| CodecError::Invalid("text"))
    }
}
