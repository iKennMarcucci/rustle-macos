use objc2_foundation::{NSDate, NSTimeZone};
use rustle_jobs::{Civil, LocalTime, civil_utc};

#[derive(Debug, Default, Clone, Copy)]
pub struct MacLocalTime;

impl LocalTime for MacLocalTime {
    /// Converts a moment to the wall-clock time of the Mac's current time zone.
    ///
    /// # Arguments
    /// * `unix` - Seconds since the Unix epoch.
    ///
    /// # Returns
    /// The local date and time, following the zone's daylight saving rules at that moment.
    fn civil(&self, unix: i64) -> Civil {
        let date = NSDate::dateWithTimeIntervalSince1970(unix as f64);
        let offset = NSTimeZone::localTimeZone().secondsFromGMTForDate(&date);
        civil_utc(unix + i64::try_from(offset).unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn local_time_matches_the_system_date_command() {
        for unix in [
            0,
            1_772_953_200,
            1_781_000_000,
            1_793_512_800,
            1_798_000_000,
        ] {
            let local = MacLocalTime.civil(unix);
            let output = std::process::Command::new("/bin/date")
                .args(["-r", &unix.to_string(), "+%Y %m %d %H %M %w"])
                .output()
                .unwrap();
            let expected = String::from_utf8(output.stdout).unwrap();
            let shown = format!(
                "{} {:02} {:02} {:02} {:02} {}",
                local.year, local.month, local.day, local.hour, local.minute, local.weekday
            );
            assert_eq!(shown, expected.trim(), "{unix}");
        }
    }
}
