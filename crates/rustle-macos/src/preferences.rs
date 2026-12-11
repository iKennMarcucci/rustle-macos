use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSLocale, NSString, NSUserDefaults};
use rustle_core::ports::SystemPreferences;

const UI_AUDIO_KEY: &str = "com.apple.sound.uiaudio.enabled";

#[derive(Debug, Default, Clone, Copy)]
pub struct MacSystemPreferences;

impl SystemPreferences for MacSystemPreferences {
    fn preferred_languages(&self) -> Vec<String> {
        NSLocale::preferredLanguages()
            .iter()
            .map(|tag| tag.to_string())
            .collect()
    }

    fn ui_sounds_enabled(&self) -> bool {
        let defaults = NSUserDefaults::standardUserDefaults();
        let key = NSString::from_str(UI_AUDIO_KEY);
        defaults.objectForKey(&key).is_none() || defaults.boolForKey(&key)
    }

    fn reduce_motion(&self) -> bool {
        NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }

    fn locale_identifier(&self) -> Option<String> {
        let identifier = NSLocale::currentLocale().localeIdentifier().to_string();
        let base = identifier.split('@').next().unwrap_or_default().to_string();
        (!base.is_empty()).then_some(base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustle_core::sound::click_variants;

    use crate::MacClickPlayer;

    #[test]
    fn reads_system_preferences() {
        let preferences = MacSystemPreferences;
        assert!(!preferences.preferred_languages().is_empty());
        let _ = preferences.ui_sounds_enabled();
        let _ = preferences.reduce_motion();
        assert!(
            preferences
                .locale_identifier()
                .is_some_and(|id| !id.is_empty())
        );
    }

    #[test]
    fn appkit_decodes_every_click_variant() {
        assert_eq!(MacClickPlayer::new(click_variants()).len(), 5);
    }
}
