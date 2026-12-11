use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_app_kit::NSSound;
use objc2_foundation::NSData;
use rustle_core::ports::UiSoundPlayer;

pub struct MacClickPlayer {
    sound: Retained<NSSound>,
}

impl MacClickPlayer {
    /// Loads the synthesized click into an in-memory `NSSound`.
    ///
    /// # Arguments
    /// * `wav` - The WAV byte stream.
    ///
    /// # Returns
    /// The player, or `None` when AppKit cannot decode the sound.
    pub fn new(wav: &[u8]) -> Option<Self> {
        NSSound::initWithData(NSSound::alloc(), &NSData::with_bytes(wav))
            .map(|sound| Self { sound })
    }
}

impl UiSoundPlayer for MacClickPlayer {
    fn play_click(&self) {
        self.sound.stop();
        self.sound.play();
    }
}
