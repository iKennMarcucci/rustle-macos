use std::borrow::Cow;

use gpui::App;

const JETBRAINS_MONO: [&[u8]; 4] = [
    include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../../../assets/fonts/JetBrainsMono-Bold.ttf"),
    include_bytes!("../../../assets/fonts/JetBrainsMono-Italic.ttf"),
    include_bytes!("../../../assets/fonts/JetBrainsMono-BoldItalic.ttf"),
];

/// Registers the bundled terminal font faces with the text system.
///
/// # Arguments
/// * `cx` - Application context.
///
/// # Errors
/// Returns the text system error when a face cannot be loaded.
pub fn register(cx: &App) -> gpui::Result<()> {
    cx.text_system().add_fonts(
        JETBRAINS_MONO
            .iter()
            .map(|face| Cow::Borrowed(*face))
            .collect(),
    )
}
