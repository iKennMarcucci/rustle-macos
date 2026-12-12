#![forbid(unsafe_code)]

mod click;
mod preferences;
mod time;

pub use click::MacClickPlayer;
pub use preferences::MacSystemPreferences;
pub use time::MacLocalTime;
