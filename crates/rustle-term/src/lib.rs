#![forbid(unsafe_code)]

mod blocks;
mod codec;
mod frozen;
mod input;
mod links;
mod markers;
mod palette;
mod shared;
mod snapshot;
mod terminal;
mod utf8;
mod wrap;

pub use blocks::{Block, BlockId, BlockInfo, BlockKind, Phase};
pub use codec::{CodecError, decode_block, encode_block};
pub use frozen::{FrozenLine, FrozenLink};
pub use input::{
    Key, Modifiers, MouseAction, MouseButton, MouseEvent, MouseModes, NamedKey,
    encode_alternate_scroll, encode_mouse,
};
pub use links::LinkKind;
pub use palette::Palette;
pub use shared::SharedTerminal;
pub use snapshot::{
    BackgroundRun, CursorShape, CursorSnapshot, Row, SelectionSpan, Snapshot, TextRun,
    UnderlineStyle,
};
pub use terminal::{
    GridSize, Link, LiveExtent, LiveLink, Modes, ScrollTarget, SelectionKind, Side, Terminal,
    TerminalEvent, ViewportPoint,
};
