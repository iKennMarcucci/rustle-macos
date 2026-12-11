pub trait UiSoundPlayer {
    /// Plays one synthesized click variant without blocking.
    ///
    /// # Arguments
    /// * `variant` - Index into the variants the player was built with.
    fn play_click(&self, variant: usize);
}

pub trait SystemPreferences {
    /// Returns the user's ordered language preferences.
    ///
    /// # Returns
    /// BCP 47 tags, most preferred first.
    fn preferred_languages(&self) -> Vec<String>;

    /// Tells whether the system setting "Play user interface sound effects" is on.
    ///
    /// # Returns
    /// True when interface sounds are enabled.
    fn ui_sounds_enabled(&self) -> bool;

    /// Tells whether the accessibility setting "Reduce motion" is on.
    ///
    /// # Returns
    /// True when animations should be skipped.
    fn reduce_motion(&self) -> bool;

    /// Returns the user's region locale, such as `es_CO`.
    ///
    /// # Returns
    /// The locale identifier, or `None` when the system does not report one.
    fn locale_identifier(&self) -> Option<String>;
}
