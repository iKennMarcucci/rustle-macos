#![forbid(unsafe_code)]

mod buffer;
mod editor;
mod history;

pub use buffer::{Buffer, Motion, Selection, byte_to_utf16, utf16_to_byte};
pub use editor::Editor;
pub use history::{History, Search, Walk};
