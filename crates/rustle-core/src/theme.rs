use crate::color::Rgba;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Appearance {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemeMode {
    /// Resolves the mode against the appearance reported by the system.
    ///
    /// # Arguments
    /// * `system` - The current system appearance.
    ///
    /// # Returns
    /// The appearance to render with.
    pub fn resolve(self, system: Appearance) -> Appearance {
        match self {
            ThemeMode::System => system,
            ThemeMode::Dark => Appearance::Dark,
            ThemeMode::Light => Appearance::Light,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StatusColors {
    pub success: Rgba,
    pub warn: Rgba,
    pub error: Rgba,
    pub info: Rgba,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThemeBase {
    pub name: String,
    pub appearance: Appearance,
    pub background: Rgba,
    pub foreground: Rgba,
    pub accent: Rgba,
    pub ansi: [Rgba; 16],
    pub status: StatusColors,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverlayColors {
    pub hover: Rgba,
    pub press: Rgba,
    pub selected: Rgba,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BorderColors {
    pub subtle: Rgba,
    pub normal: Rgba,
    pub strong: Rgba,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextColors {
    pub primary: Rgba,
    pub secondary: Rgba,
    pub tertiary: Rgba,
    pub disabled: Rgba,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockColors {
    pub failed_fill: Rgba,
    pub failed_rail: Rgba,
    pub selected_border: Rgba,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub name: String,
    pub appearance: Appearance,
    pub background: Rgba,
    pub foreground: Rgba,
    pub accent: Rgba,
    pub accent_fill: Rgba,
    pub on_accent: Rgba,
    pub surface: [Rgba; 4],
    pub overlay: OverlayColors,
    pub border: BorderColors,
    pub text: TextColors,
    pub block: BlockColors,
    pub link: Rgba,
    pub lint_error: Rgba,
    pub status: StatusColors,
    pub selection: Rgba,
    pub scrim: Rgba,
    pub focus_ring: Rgba,
    pub ansi: [Rgba; 16],
}

const SURFACE_MIX: [f32; 4] = [0.04, 0.08, 0.12, 0.18];
const MIN_LIGHT_CONTRAST: f32 = 4.5;
const LIGHT_BLACK_CONTRAST: f32 = 15.0;

const DARK_ANSI: [u32; 16] = [
    0x5C6370, 0xF0727A, 0x8BD5A0, 0xE9C77B, 0x7AB2F5, 0xC792EA, 0x6CD3D0, 0xD8DCE2, 0x8A919C,
    0xFF9AA0, 0xB2E8C1, 0xF5DDA5, 0xA6CBFA, 0xDDB6F3, 0x9BE6E3, 0xFFFFFF,
];

const DARK_STATUS: StatusColors = StatusColors {
    success: Rgba::from_hex(0x3FB37F),
    warn: Rgba::from_hex(0xD9A23A),
    error: Rgba::from_hex(0xE0574A),
    info: Rgba::from_hex(0x5AA7F0),
};

impl Theme {
    /// Derives every themed role from the base colors.
    ///
    /// # Arguments
    /// * `base` - Background, foreground, accent, ANSI palette and status colors.
    ///
    /// # Returns
    /// The complete theme.
    pub fn derive(base: &ThemeBase) -> Self {
        let fg = base.foreground;
        let bg = base.background;
        let red = base.ansi[1];
        let accent_fill = base
            .accent
            .with_min_contrast(Rgba::WHITE, MIN_LIGHT_CONTRAST);
        Self {
            name: base.name.clone(),
            appearance: base.appearance,
            background: bg,
            foreground: fg,
            accent: base.accent,
            accent_fill,
            on_accent: readable_on(accent_fill),
            surface: SURFACE_MIX.map(|amount| bg.mix(fg, amount)),
            overlay: OverlayColors {
                hover: fg.with_alpha(0.06),
                press: fg.with_alpha(0.12),
                selected: base.accent.with_alpha(0.22),
            },
            border: BorderColors {
                subtle: fg.with_alpha(0.08),
                normal: fg.with_alpha(0.14),
                strong: fg.with_alpha(0.24),
            },
            text: TextColors {
                primary: fg.with_alpha(0.92),
                secondary: fg.with_alpha(0.64),
                tertiary: fg.with_alpha(0.44),
                disabled: fg.with_alpha(0.28),
            },
            block: BlockColors {
                failed_fill: red.with_alpha(0.09),
                failed_rail: red,
                selected_border: base.accent,
            },
            link: base.accent,
            lint_error: base.status.error,
            status: base.status,
            selection: base.accent.with_alpha(0.32),
            scrim: Rgba::BLACK.with_alpha(match base.appearance {
                Appearance::Dark => 0.55,
                Appearance::Light => 0.25,
            }),
            focus_ring: base.accent.with_alpha(0.6),
            ansi: base.ansi,
        }
    }

    /// Returns the built-in Rustle theme for an appearance.
    ///
    /// # Arguments
    /// * `appearance` - Dark or light.
    ///
    /// # Returns
    /// Rustle Dark or Rustle Light.
    pub fn builtin(appearance: Appearance) -> Self {
        match appearance {
            Appearance::Dark => Self::derive(&dark_base()),
            Appearance::Light => Self::derive(&light_base()),
        }
    }
}

/// Builds the base colors of Rustle Dark.
///
/// # Returns
/// The dark theme base.
pub fn dark_base() -> ThemeBase {
    ThemeBase {
        name: "Rustle Dark".into(),
        appearance: Appearance::Dark,
        background: Rgba::from_hex(0x0A0C0F),
        foreground: Rgba::from_hex(0xE8EAED),
        accent: Rgba::from_hex(0x1597C1),
        ansi: DARK_ANSI.map(Rgba::from_hex),
        status: DARK_STATUS,
    }
}

/// Builds the base colors of Rustle Light, deriving readable ANSI and status colors.
///
/// # Returns
/// The light theme base.
pub fn light_base() -> ThemeBase {
    let background = Rgba::from_hex(0xFBFBFA);
    let readable = |color: Rgba| color.with_min_contrast(background, MIN_LIGHT_CONTRAST);
    let mut ansi = DARK_ANSI.map(|hex| readable(Rgba::from_hex(hex)));
    ansi[0] = Rgba::from_hex(DARK_ANSI[0]).with_min_contrast(background, LIGHT_BLACK_CONTRAST);
    ThemeBase {
        name: "Rustle Light".into(),
        appearance: Appearance::Light,
        background,
        foreground: Rgba::from_hex(0x16181C),
        accent: Rgba::from_hex(0x0E7FA6),
        ansi,
        status: StatusColors {
            success: readable(DARK_STATUS.success),
            warn: readable(DARK_STATUS.warn),
            error: readable(DARK_STATUS.error),
            info: readable(DARK_STATUS.info),
        },
    }
}

/// Picks white text when it is readable on a fill color, else the better of black and white.
///
/// # Arguments
/// * `fill` - The opaque fill color.
///
/// # Returns
/// Black or white, whichever contrasts more.
fn readable_on(fill: Rgba) -> Rgba {
    if fill.contrast(Rgba::WHITE) >= MIN_LIGHT_CONTRAST
        || fill.contrast(Rgba::WHITE) >= fill.contrast(Rgba::BLACK)
    {
        Rgba::WHITE
    } else {
        Rgba::BLACK
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_tokens_match_the_spec() {
        let theme = Theme::builtin(Appearance::Dark);
        assert_eq!(theme.background.to_hex(), "#0A0C0F");
        assert_eq!(theme.accent.to_hex(), "#1597C1");
        assert_eq!(
            theme.surface[0],
            theme.background.mix(theme.foreground, 0.04)
        );
        assert!((theme.text.secondary.a - 0.64).abs() < 1e-6);
        assert!((theme.scrim.a - 0.55).abs() < 1e-6);
        assert_eq!(theme.block.failed_rail.to_hex(), "#F0727A");
    }

    #[test]
    fn light_ansi_and_status_are_readable() {
        let theme = Theme::builtin(Appearance::Light);
        for (index, color) in theme.ansi.iter().enumerate() {
            assert!(
                color.contrast(theme.background) >= MIN_LIGHT_CONTRAST,
                "ansi {index} {} too light",
                color.to_hex()
            );
        }
        let status = theme.status;
        for color in [status.success, status.warn, status.error, status.info] {
            assert!(color.contrast(theme.background) >= MIN_LIGHT_CONTRAST);
        }
        assert!((theme.scrim.a - 0.25).abs() < 1e-6);
    }

    #[test]
    fn light_black_reads_on_every_chromatic_ansi() {
        let ansi = Theme::builtin(Appearance::Light).ansi;
        for index in (1..=6).chain(9..=14) {
            assert!(
                ansi[0].contrast(ansi[index]) >= 3.0,
                "black on ansi {index} {}",
                ansi[index].to_hex()
            );
        }
    }

    #[test]
    fn text_on_accent_is_readable() {
        for appearance in [Appearance::Dark, Appearance::Light] {
            let theme = Theme::builtin(appearance);
            assert_eq!(theme.on_accent, Rgba::WHITE);
            assert!(theme.on_accent.contrast(theme.accent_fill) >= MIN_LIGHT_CONTRAST);
        }
    }

    #[test]
    fn mode_resolution() {
        assert_eq!(
            ThemeMode::System.resolve(Appearance::Light),
            Appearance::Light
        );
        assert_eq!(ThemeMode::Dark.resolve(Appearance::Light), Appearance::Dark);
        assert_eq!(
            ThemeMode::Light.resolve(Appearance::Dark),
            Appearance::Light
        );
    }
}
