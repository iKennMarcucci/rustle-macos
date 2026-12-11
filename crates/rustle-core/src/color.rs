#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const BLACK: Rgba = Rgba::opaque(0.0, 0.0, 0.0);
    pub const WHITE: Rgba = Rgba::opaque(1.0, 1.0, 1.0);

    /// Creates an opaque color from sRGB channels in the 0..=1 range.
    ///
    /// # Arguments
    /// * `r` - Red channel.
    /// * `g` - Green channel.
    /// * `b` - Blue channel.
    ///
    /// # Returns
    /// The color with alpha 1.
    pub const fn opaque(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b, a: 1.0 }
    }

    /// Creates an opaque color from a `0xRRGGBB` value.
    ///
    /// # Arguments
    /// * `hex` - The packed 24-bit color.
    ///
    /// # Returns
    /// The decoded color with alpha 1.
    pub const fn from_hex(hex: u32) -> Self {
        Self::opaque(
            ((hex >> 16) & 0xFF) as f32 / 255.0,
            ((hex >> 8) & 0xFF) as f32 / 255.0,
            (hex & 0xFF) as f32 / 255.0,
        )
    }

    /// Parses a `#RRGGBB` or `#RRGGBBAA` string.
    ///
    /// # Arguments
    /// * `text` - The hex string, with or without the leading `#`.
    ///
    /// # Returns
    /// The color, or `None` when the text is not a valid hex color.
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#').unwrap_or(text);
        if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(digits, 16).ok()?;
        match digits.len() {
            6 => Some(Self::from_hex(value)),
            8 => Some(Self::from_hex(value >> 8).with_alpha((value & 0xFF) as f32 / 255.0)),
            _ => None,
        }
    }

    /// Formats the color as `#RRGGBB`, ignoring alpha.
    ///
    /// # Returns
    /// The upper-case hex string.
    pub fn to_hex(self) -> String {
        format!(
            "#{:02X}{:02X}{:02X}",
            channel_byte(self.r),
            channel_byte(self.g),
            channel_byte(self.b)
        )
    }

    /// Returns the same color with another alpha.
    ///
    /// # Arguments
    /// * `alpha` - The new alpha in the 0..=1 range.
    ///
    /// # Returns
    /// The color with the given alpha.
    pub const fn with_alpha(self, alpha: f32) -> Self {
        Self { a: alpha, ..self }
    }

    /// Mixes this color toward another one in sRGB space.
    ///
    /// # Arguments
    /// * `other` - The color to move toward.
    /// * `amount` - Fraction of `other`, from 0 (self) to 1 (other).
    ///
    /// # Returns
    /// The opaque mixed color.
    pub fn mix(self, other: Rgba, amount: f32) -> Self {
        let t = amount.clamp(0.0, 1.0);
        Self::opaque(
            self.r + (other.r - self.r) * t,
            self.g + (other.g - self.g) * t,
            self.b + (other.b - self.b) * t,
        )
    }

    /// Composites this color over an opaque background.
    ///
    /// # Arguments
    /// * `background` - The opaque color underneath.
    ///
    /// # Returns
    /// The resulting opaque color.
    pub fn over(self, background: Rgba) -> Self {
        background.mix(self.with_alpha(1.0), self.a)
    }

    /// Computes the WCAG relative luminance of the opaque color.
    ///
    /// # Returns
    /// The luminance in the 0..=1 range.
    pub fn luminance(self) -> f32 {
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }

    /// Computes the WCAG contrast ratio against another opaque color.
    ///
    /// # Arguments
    /// * `other` - The color to compare with.
    ///
    /// # Returns
    /// The ratio between 1 and 21.
    pub fn contrast(self, other: Rgba) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        let (hi, lo) = if a > b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    }

    /// Changes the HSL lightness, keeping hue and saturation, until a contrast ratio is reached.
    ///
    /// # Arguments
    /// * `background` - The opaque background the color is read on.
    /// * `ratio` - The minimum contrast ratio to reach.
    ///
    /// # Returns
    /// The closest lightness that meets the ratio, or black or white.
    pub fn with_min_contrast(self, background: Rgba, ratio: f32) -> Self {
        if self.contrast(background) >= ratio {
            return self;
        }
        let (hue, saturation, lightness) = self.to_hsl();
        let darken = background.luminance() > 0.5;
        let target = if darken { 0.0 } else { 1.0 };
        (1..=200)
            .map(|step| {
                let t = step as f32 / 200.0;
                Rgba::from_hsl(hue, saturation, lightness + (target - lightness) * t)
            })
            .find(|candidate| candidate.contrast(background) >= ratio)
            .unwrap_or(if darken { Rgba::BLACK } else { Rgba::WHITE })
    }

    /// Converts the color to hue, saturation and lightness.
    ///
    /// # Returns
    /// Hue in degrees (0..360), saturation and lightness in 0..=1.
    pub fn to_hsl(self) -> (f32, f32, f32) {
        let max = self.r.max(self.g).max(self.b);
        let min = self.r.min(self.g).min(self.b);
        let lightness = (max + min) / 2.0;
        let delta = max - min;
        if delta <= f32::EPSILON {
            return (0.0, 0.0, lightness);
        }
        let saturation = delta / (1.0 - (2.0 * lightness - 1.0).abs());
        let hue = if max == self.r {
            60.0 * ((self.g - self.b) / delta).rem_euclid(6.0)
        } else if max == self.g {
            60.0 * ((self.b - self.r) / delta + 2.0)
        } else {
            60.0 * ((self.r - self.g) / delta + 4.0)
        };
        (hue, saturation.clamp(0.0, 1.0), lightness)
    }

    /// Creates an opaque color from hue, saturation and lightness.
    ///
    /// # Arguments
    /// * `hue` - Hue in degrees.
    /// * `saturation` - Saturation in 0..=1.
    /// * `lightness` - Lightness in 0..=1.
    ///
    /// # Returns
    /// The color.
    pub fn from_hsl(hue: f32, saturation: f32, lightness: f32) -> Self {
        let lightness = lightness.clamp(0.0, 1.0);
        let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation.clamp(0.0, 1.0);
        let sector = hue.rem_euclid(360.0) / 60.0;
        let x = chroma * (1.0 - (sector.rem_euclid(2.0) - 1.0).abs());
        let (r, g, b) = match sector as u32 {
            0 => (chroma, x, 0.0),
            1 => (x, chroma, 0.0),
            2 => (0.0, chroma, x),
            3 => (0.0, x, chroma),
            4 => (x, 0.0, chroma),
            _ => (chroma, 0.0, x),
        };
        let m = lightness - chroma / 2.0;
        Self::opaque(r + m, g + m, b + m)
    }
}

/// Converts a 0..=1 channel to a byte.
///
/// # Arguments
/// * `value` - The channel value.
///
/// # Returns
/// The rounded and clamped byte.
fn channel_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Converts an sRGB channel to linear light.
///
/// # Arguments
/// * `value` - The gamma-encoded channel.
///
/// # Returns
/// The linear channel value.
fn linear(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip() {
        assert_eq!(Rgba::from_hex(0x1597C1).to_hex(), "#1597C1");
        assert_eq!(
            Rgba::parse("#0A0C0F").map(Rgba::to_hex),
            Some("#0A0C0F".into())
        );
        assert_eq!(Rgba::parse("zz"), None);
        assert_eq!(Rgba::parse("#12345"), None);
        let with_alpha = Rgba::parse("#FFFFFF80").unwrap();
        assert!((with_alpha.a - 128.0 / 255.0).abs() < 1e-6);
    }

    #[test]
    fn contrast_matches_wcag_reference() {
        assert!((Rgba::BLACK.contrast(Rgba::WHITE) - 21.0).abs() < 0.01);
        assert!((Rgba::WHITE.contrast(Rgba::WHITE) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn min_contrast_is_reached() {
        let bg = Rgba::from_hex(0xFBFBFA);
        let yellow = Rgba::from_hex(0xE9C77B);
        assert!(yellow.contrast(bg) < 4.5);
        assert!(yellow.with_min_contrast(bg, 4.5).contrast(bg) >= 4.5);
    }

    #[test]
    fn hsl_round_trip_and_saturation_is_kept() {
        for hex in [0x1597C1, 0xE9C77B, 0x8BD5A0, 0x5C6370, 0xFFFFFF, 0x000000] {
            let color = Rgba::from_hex(hex);
            let (h, s, l) = color.to_hsl();
            assert_eq!(Rgba::from_hsl(h, s, l).to_hex(), color.to_hex());
        }
        let green = Rgba::from_hex(0x8BD5A0);
        let darker = green.with_min_contrast(Rgba::from_hex(0xFBFBFA), 4.5);
        assert!((darker.to_hsl().1 - green.to_hsl().1).abs() < 0.02);
        assert_eq!(green.with_min_contrast(Rgba::BLACK, 4.5), green);
    }

    #[test]
    fn alpha_over_background() {
        let half_white = Rgba::WHITE.with_alpha(0.5);
        let result = half_white.over(Rgba::BLACK);
        assert!((result.r - 0.5).abs() < 1e-6 && result.a == 1.0);
    }
}
