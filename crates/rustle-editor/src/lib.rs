#![forbid(unsafe_code)]

mod buffer;
pub mod complete;
mod editor;
mod history;
mod layout;
pub mod specs;

pub use buffer::{Buffer, Motion, Selection, TAB_CELLS, byte_to_utf16, cells, utf16_to_byte};
pub use editor::Editor;
pub use history::{History, Search, Walk};
pub use layout::{Layout, width};
