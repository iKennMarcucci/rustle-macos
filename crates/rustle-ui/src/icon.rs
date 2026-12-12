use gpui::{App, Hsla, IntoElement, RenderOnce, Styled, Window, px, svg};
use rustle_core::metrics::size;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    Sessions,
    Jobs,
    Control,
    Alias,
    Plus,
    Search,
    Close,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    More,
    Check,
    Trash,
    Pencil,
    Copy,
    Sidebar,
    Info,
    Warning,
    Error,
    Success,
    Play,
    Stop,
    Terminal,
    Pin,
    Incognito,
    Folder,
    File,
    Flag,
    Function,
    Value,
    Keyword,
    Suggest,
    Pause,
    Clock,
    ArrowUp,
    ArrowDown,
    History,
    Duplicate,
}

impl Icon {
    /// Returns the embedded SVG source of the icon.
    ///
    /// # Returns
    /// The SVG bytes.
    pub fn data(self) -> &'static [u8] {
        match self {
            Icon::Sessions => include_bytes!("../../../assets/icons/sessions.svg"),
            Icon::Jobs => include_bytes!("../../../assets/icons/jobs.svg"),
            Icon::Control => include_bytes!("../../../assets/icons/control.svg"),
            Icon::Alias => include_bytes!("../../../assets/icons/alias.svg"),
            Icon::Plus => include_bytes!("../../../assets/icons/plus.svg"),
            Icon::Search => include_bytes!("../../../assets/icons/search.svg"),
            Icon::Close => include_bytes!("../../../assets/icons/close.svg"),
            Icon::ChevronDown => include_bytes!("../../../assets/icons/chevron-down.svg"),
            Icon::ChevronLeft => include_bytes!("../../../assets/icons/chevron-left.svg"),
            Icon::ChevronRight => include_bytes!("../../../assets/icons/chevron-right.svg"),
            Icon::More => include_bytes!("../../../assets/icons/more.svg"),
            Icon::Check => include_bytes!("../../../assets/icons/check.svg"),
            Icon::Trash => include_bytes!("../../../assets/icons/trash.svg"),
            Icon::Pencil => include_bytes!("../../../assets/icons/pencil.svg"),
            Icon::Copy => include_bytes!("../../../assets/icons/copy.svg"),
            Icon::Sidebar => include_bytes!("../../../assets/icons/sidebar.svg"),
            Icon::Info => include_bytes!("../../../assets/icons/info.svg"),
            Icon::Warning => include_bytes!("../../../assets/icons/warning.svg"),
            Icon::Error => include_bytes!("../../../assets/icons/error.svg"),
            Icon::Success => include_bytes!("../../../assets/icons/success.svg"),
            Icon::Play => include_bytes!("../../../assets/icons/play.svg"),
            Icon::Stop => include_bytes!("../../../assets/icons/stop.svg"),
            Icon::Terminal => include_bytes!("../../../assets/icons/terminal.svg"),
            Icon::Pin => include_bytes!("../../../assets/icons/pin.svg"),
            Icon::Incognito => include_bytes!("../../../assets/icons/incognito.svg"),
            Icon::Folder => include_bytes!("../../../assets/icons/folder.svg"),
            Icon::File => include_bytes!("../../../assets/icons/file.svg"),
            Icon::Flag => include_bytes!("../../../assets/icons/flag.svg"),
            Icon::Function => include_bytes!("../../../assets/icons/function.svg"),
            Icon::Value => include_bytes!("../../../assets/icons/value.svg"),
            Icon::Keyword => include_bytes!("../../../assets/icons/keyword.svg"),
            Icon::Suggest => include_bytes!("../../../assets/icons/suggest.svg"),
            Icon::Pause => include_bytes!("../../../assets/icons/pause.svg"),
            Icon::Clock => include_bytes!("../../../assets/icons/clock.svg"),
            Icon::ArrowUp => include_bytes!("../../../assets/icons/arrow-up.svg"),
            Icon::ArrowDown => include_bytes!("../../../assets/icons/arrow-down.svg"),
            Icon::History => include_bytes!("../../../assets/icons/history.svg"),
            Icon::Duplicate => include_bytes!("../../../assets/icons/duplicate.svg"),
        }
    }
}

#[derive(IntoElement)]
pub struct IconView {
    icon: Icon,
    color: Hsla,
    size: f32,
}

impl IconView {
    /// Creates a 16 px icon.
    ///
    /// # Arguments
    /// * `icon` - Which icon to draw.
    /// * `color` - The stroke color.
    ///
    /// # Returns
    /// The icon element.
    pub fn new(icon: Icon, color: Hsla) -> Self {
        Self {
            icon,
            color,
            size: size::ICON,
        }
    }

    /// Overrides the rendered size.
    ///
    /// # Arguments
    /// * `pixels` - Width and height in pixels.
    ///
    /// # Returns
    /// The resized icon.
    pub fn size(mut self, pixels: f32) -> Self {
        self.size = pixels;
        self
    }
}

impl RenderOnce for IconView {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        svg()
            .data(self.icon.data())
            .size(px(self.size))
            .flex_none()
            .text_color(self.color)
    }
}
