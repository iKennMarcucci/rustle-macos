use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use rustle_core::color::Rgba;

const CUBE_LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
const CUBE_START: u8 = 16;
const GRAY_START: u8 = 232;
const DIM_AMOUNT: f32 = 0.34;
const MIN_TEXT_CONTRAST: f32 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub ansi: [Rgba; 16],
    pub foreground: Rgba,
    pub background: Rgba,
    pub cursor: Rgba,
    pub link: Rgba,
}

impl Palette {
    /// Resolves an xterm 256-color index without overrides.
    ///
    /// # Arguments
    /// * `index` - The palette index.
    ///
    /// # Returns
    /// ANSI colors from the theme, then the 6×6×6 cube, then the 24-step gray ramp.
    pub fn indexed(&self, index: u8) -> Rgba {
        if index < CUBE_START {
            return self.ansi[usize::from(index)];
        }
        if index < GRAY_START {
            let offset = index - CUBE_START;
            let level = |value: u8| f32::from(CUBE_LEVELS[usize::from(value)]) / 255.0;
            return Rgba::opaque(
                level(offset / 36),
                level((offset / 6) % 6),
                level(offset % 6),
            );
        }
        let gray = f32::from(8 + (index - GRAY_START) * 10) / 255.0;
        Rgba::opaque(gray, gray, gray)
    }
}

/// Converts a vte color to a rustle color.
///
/// # Arguments
/// * `rgb` - The 8-bit color.
///
/// # Returns
/// The opaque color.
pub(crate) fn from_rgb(rgb: Rgb) -> Rgba {
    Rgba::opaque(
        f32::from(rgb.r) / 255.0,
        f32::from(rgb.g) / 255.0,
        f32::from(rgb.b) / 255.0,
    )
}

/// Converts a rustle color to an 8-bit vte color.
///
/// # Arguments
/// * `color` - The color to convert.
///
/// # Returns
/// The rounded 8-bit color.
pub(crate) fn to_rgb(color: Rgba) -> Rgb {
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgb {
        r: byte(color.r),
        g: byte(color.g),
        b: byte(color.b),
    }
}

pub(crate) struct ColorResolver<'a> {
    pub palette: &'a Palette,
    pub overrides: &'a Colors,
}

impl ColorResolver<'_> {
    /// Resolves a palette slot, honoring OSC 4 / 10 / 11 / 12 overrides.
    ///
    /// # Arguments
    /// * `index` - Slot index: 0–255, or a `NamedColor` value above 255.
    ///
    /// # Returns
    /// The effective color of the slot.
    pub fn slot(&self, index: usize) -> Rgba {
        if let Some(rgb) = self.overrides[index] {
            return from_rgb(rgb);
        }
        match index {
            0..=255 => self.palette.indexed(u8::try_from(index).unwrap_or(0)),
            value if value == NamedColor::Background as usize => self.palette.background,
            value if value == NamedColor::Cursor as usize => self.palette.cursor,
            _ => self.palette.foreground,
        }
    }

    /// Resolves a cell color.
    ///
    /// # Arguments
    /// * `color` - The cell's color reference.
    ///
    /// # Returns
    /// The concrete color, with dim variants blended toward the background.
    pub fn color(&self, color: Color) -> Rgba {
        match color {
            Color::Spec(rgb) => from_rgb(rgb),
            Color::Indexed(index) => self.slot(usize::from(index)),
            Color::Named(named) => self.named(named),
        }
    }

    /// Resolves a named color.
    ///
    /// # Arguments
    /// * `named` - The named color.
    ///
    /// # Returns
    /// The concrete color.
    fn named(&self, named: NamedColor) -> Rgba {
        let index = named as usize;
        if index < 16
            || index == NamedColor::Foreground as usize
            || index == NamedColor::Background as usize
            || index == NamedColor::Cursor as usize
        {
            return self.slot(index);
        }
        if named == NamedColor::BrightForeground {
            return self.slot(NamedColor::Foreground as usize);
        }
        if named == NamedColor::DimForeground {
            return self.dim(self.slot(NamedColor::Foreground as usize));
        }
        let base = index - NamedColor::DimBlack as usize;
        self.dim(self.slot(base))
    }

    /// Keeps neutral text readable on a colored background by falling back to the theme's base colors.
    ///
    /// # Arguments
    /// * `source` - The cell color the text comes from.
    /// * `text` - The resolved text color.
    /// * `background` - The painted background under the text.
    ///
    /// # Returns
    /// `text`, or whichever of foreground and background contrasts more with `background`.
    pub fn legible(&self, source: Color, text: Rgba, background: Rgba) -> Rgba {
        if !is_neutral(source) || text.contrast(background) >= MIN_TEXT_CONTRAST {
            return text;
        }
        let foreground = self.slot(NamedColor::Foreground as usize);
        let base = self.slot(NamedColor::Background as usize);
        if foreground.contrast(background) >= base.contrast(background) {
            foreground
        } else {
            base
        }
    }

    /// Blends a color toward the background for the DIM attribute.
    ///
    /// # Arguments
    /// * `color` - The full-strength color.
    ///
    /// # Returns
    /// The dimmed color.
    pub fn dim(&self, color: Rgba) -> Rgba {
        color.mix(self.slot(NamedColor::Background as usize), DIM_AMOUNT)
    }
}

/// Tells whether a cell color is a neutral text color: ANSI black or white, or the default foreground.
///
/// # Arguments
/// * `color` - The cell's color reference.
///
/// # Returns
/// `true` for neutral colors, `false` for chromatic, cube, gray-ramp and RGB colors.
fn is_neutral(color: Color) -> bool {
    match color {
        Color::Indexed(index) => matches!(index, 0 | 7 | 8 | 15),
        Color::Named(named) => matches!(
            named,
            NamedColor::Black
                | NamedColor::White
                | NamedColor::BrightBlack
                | NamedColor::BrightWhite
                | NamedColor::DimBlack
                | NamedColor::DimWhite
                | NamedColor::Foreground
                | NamedColor::BrightForeground
                | NamedColor::DimForeground
        ),
        Color::Spec(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette() -> Palette {
        let mut ansi = [Rgba::BLACK; 16];
        ansi[1] = Rgba::from_hex(0xF0727A);
        Palette {
            ansi,
            foreground: Rgba::from_hex(0xE8EAED),
            background: Rgba::from_hex(0x0A0C0F),
            cursor: Rgba::from_hex(0x1597C1),
            link: Rgba::from_hex(0x3DB6E0),
        }
    }

    #[test]
    fn cube_and_gray_ramp_match_xterm() {
        let palette = palette();
        assert_eq!(palette.indexed(16).to_hex(), "#000000");
        assert_eq!(palette.indexed(196).to_hex(), "#FF0000");
        assert_eq!(palette.indexed(231).to_hex(), "#FFFFFF");
        assert_eq!(palette.indexed(232).to_hex(), "#080808");
        assert_eq!(palette.indexed(255).to_hex(), "#EEEEEE");
        assert_eq!(palette.indexed(1).to_hex(), "#F0727A");
    }

    #[test]
    fn overrides_and_dim_colors() {
        let palette = palette();
        let mut overrides = Colors::default();
        overrides[NamedColor::Background] = Some(Rgb { r: 1, g: 2, b: 3 });
        let resolver = ColorResolver {
            palette: &palette,
            overrides: &overrides,
        };
        assert_eq!(
            resolver
                .color(Color::Named(NamedColor::Background))
                .to_hex(),
            "#010203"
        );
        assert_eq!(
            resolver.color(Color::Named(NamedColor::Red)).to_hex(),
            "#F0727A"
        );
        let dim = resolver.color(Color::Named(NamedColor::DimRed));
        assert!(dim.luminance() < palette.ansi[1].luminance());
        assert_eq!(
            to_rgb(Rgba::from_hex(0x1597C1)),
            Rgb {
                r: 0x15,
                g: 0x97,
                b: 0xC1
            }
        );
    }
}
