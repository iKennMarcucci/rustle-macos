#![allow(dead_code)]

use rustle_core::color::Rgba;
use rustle_term::{GridSize, Palette, Terminal};

pub fn palette() -> Palette {
    let mut ansi = [Rgba::from_hex(0x808080); 16];
    ansi[1] = Rgba::from_hex(0xF0727A);
    Palette {
        ansi,
        foreground: Rgba::from_hex(0xE8EAED),
        background: Rgba::from_hex(0x0A0C0F),
        cursor: Rgba::from_hex(0x1597C1),
        link: Rgba::from_hex(0x3DB6E0),
    }
}

pub fn grid(columns: u16, rows: u16) -> GridSize {
    GridSize {
        columns,
        rows,
        cell_width: 8,
        cell_height: 16,
    }
}

pub fn terminal(columns: u16, rows: u16) -> Terminal {
    Terminal::new(grid(columns, rows), palette(), 1000)
}
