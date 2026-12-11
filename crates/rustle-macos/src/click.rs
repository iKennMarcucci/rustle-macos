use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_app_kit::NSSound;
use objc2_foundation::NSData;
use rustle_core::ports::UiSoundPlayer;

pub struct MacClickPlayer {
    sounds: Vec<Retained<NSSound>>,
}

impl MacClickPlayer {
    /// Loads every synthesized click variant into an in-memory `NSSound`.
    ///
    /// # Arguments
    /// * `variants` - WAV byte streams, one per variant.
    ///
    /// # Returns
    /// The player; variants AppKit cannot decode are skipped.
    pub fn new(variants: Vec<Vec<u8>>) -> Self {
        let sounds = variants
            .into_iter()
            .filter_map(|wav| NSSound::initWithData(NSSound::alloc(), &NSData::with_bytes(&wav)))
            .collect();
        Self { sounds }
    }

    /// Returns how many variants were decoded.
    ///
    /// # Returns
    /// The number of playable variants.
    pub fn len(&self) -> usize {
        self.sounds.len()
    }

    /// Tells whether no variant could be decoded.
    ///
    /// # Returns
    /// True when the player is silent.
    pub fn is_empty(&self) -> bool {
        self.sounds.is_empty()
    }
}

impl UiSoundPlayer for MacClickPlayer {
    fn play_click(&self, variant: usize) {
        if self.sounds.is_empty() {
            return;
        }
        let sound = &self.sounds[variant % self.sounds.len()];
        sound.stop();
        sound.play();
    }
}
