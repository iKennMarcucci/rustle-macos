use rustle_core::i18n::Language;

use crate::calendar::{SECONDS_PER_DAY, civil_from_days, days_from_civil, weekday};
use crate::cron::{CronError, CronExpr};

pub const MAX_MISSED: u32 = 1000;

const MINUTE_MS: i64 = 60_000;
const MAX_INTERVAL_MS: i64 = 365 * SECONDS_PER_DAY * 1000;
const SEARCH_DAYS: i64 = 5 * 366;
const OFFSET_WINDOW: i64 = 14 * 3600;
const OVERLAP_WINDOW: i64 = 3 * 3600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Civil {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub weekday: u8,
}

pub trait LocalTime {
    /// Converts a moment to the wall-clock time of the user's time zone.
    ///
    /// # Arguments
    /// * `unix` - Seconds since the Unix epoch.
    ///
    /// # Returns
    /// The local date and time, to the minute.
    fn civil(&self, unix: i64) -> Civil;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedOffset(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Minutes,
    Hours,
    Days,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Every {
    pub amount: u32,
    pub unit: Unit,
    pub anchor_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Schedule {
    #[default]
    Off,
    Every(Every),
    Cron(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleError {
    Interval,
    Cron(CronError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Timing {
    Every { interval_ms: i64, anchor_ms: i64 },
    Cron(CronExpr),
}

impl LocalTime for FixedOffset {
    /// Converts a moment to the time of a zone with a constant offset.
    ///
    /// # Arguments
    /// * `unix` - Seconds since the Unix epoch.
    ///
    /// # Returns
    /// The local date and time.
    fn civil(&self, unix: i64) -> Civil {
        civil_utc(unix + self.0)
    }
}

/// Converts seconds since the epoch to a UTC date and time.
///
/// # Arguments
/// * `unix` - Seconds since the Unix epoch.
///
/// # Returns
/// The date and time, to the minute.
pub fn civil_utc(unix: i64) -> Civil {
    let days = unix.div_euclid(SECONDS_PER_DAY);
    let seconds = unix.rem_euclid(SECONDS_PER_DAY);
    let (year, month, day) = civil_from_days(days);
    Civil {
        year,
        month,
        day,
        hour: u8::try_from(seconds / 3600).unwrap_or(0),
        minute: u8::try_from(seconds % 3600 / 60).unwrap_or(0),
        weekday: weekday(days),
    }
}

/// Reads a wall-clock time as if it were UTC.
///
/// # Arguments
/// * `civil` - The date and time.
///
/// # Returns
/// Seconds since the epoch of that time in UTC.
fn as_utc(civil: &Civil) -> i64 {
    days_from_civil(civil.year, civil.month, civil.day) * SECONDS_PER_DAY
        + i64::from(civil.hour) * 3600
        + i64::from(civil.minute) * 60
}

/// Measures the zone's offset at a moment.
///
/// # Arguments
/// * `zone` - The time zone.
/// * `unix` - Seconds since the epoch.
///
/// # Returns
/// Seconds east of UTC.
fn offset(zone: &dyn LocalTime, unix: i64) -> i64 {
    let minute = unix - unix.rem_euclid(60);
    as_utc(&zone.civil(minute)) - minute
}

impl Unit {
    /// Returns the length of one unit.
    ///
    /// # Returns
    /// Milliseconds.
    fn millis(self) -> i64 {
        match self {
            Unit::Minutes => MINUTE_MS,
            Unit::Hours => 60 * MINUTE_MS,
            Unit::Days => SECONDS_PER_DAY * 1000,
        }
    }
}

impl Schedule {
    /// Tells whether the job runs on its own.
    ///
    /// # Returns
    /// False for `Off`.
    pub fn is_on(&self) -> bool {
        !matches!(self, Schedule::Off)
    }

    /// Checks the schedule and prepares it for computing fire times.
    ///
    /// # Returns
    /// The timing, or `None` for `Off`.
    ///
    /// # Errors
    /// `Interval` outside one minute to 365 days, or the cron expression's error.
    pub fn timing(&self) -> Result<Option<Timing>, ScheduleError> {
        match self {
            Schedule::Off => Ok(None),
            Schedule::Every(every) => {
                let interval_ms = i64::from(every.amount).saturating_mul(every.unit.millis());
                if (MINUTE_MS..=MAX_INTERVAL_MS).contains(&interval_ms) {
                    Ok(Some(Timing::Every {
                        interval_ms,
                        anchor_ms: every.anchor_ms,
                    }))
                } else {
                    Err(ScheduleError::Interval)
                }
            }
            Schedule::Cron(text) => CronExpr::parse(text)
                .map(|expr| Some(Timing::Cron(expr)))
                .map_err(ScheduleError::Cron),
        }
    }
}

/// Finds the first fire time after a moment.
///
/// # Arguments
/// * `timing` - The schedule.
/// * `after_ms` - The moment, in Unix milliseconds; a fire exactly then does not count.
/// * `zone` - The user's time zone.
///
/// # Returns
/// The fire time in Unix milliseconds, or `None` when nothing fires in the next five years.
pub fn next_fire(timing: &Timing, after_ms: i64, zone: &dyn LocalTime) -> Option<i64> {
    match timing {
        Timing::Every {
            interval_ms,
            anchor_ms,
        } => {
            let periods = (after_ms - anchor_ms).div_euclid(*interval_ms) + 1;
            Some(anchor_ms + periods.max(1) * interval_ms)
        }
        Timing::Cron(expr) => next_cron(expr, after_ms, zone),
    }
}

/// Finds the first minute after a moment that a cron expression matches in local time.
///
/// # Arguments
/// * `expr` - The expression.
/// * `after_ms` - The moment, in Unix milliseconds.
/// * `zone` - The user's time zone.
///
/// # Returns
/// The fire time in Unix milliseconds, or `None` within five years.
fn next_cron(expr: &CronExpr, after_ms: i64, zone: &dyn LocalTime) -> Option<i64> {
    let after = after_ms.div_euclid(1000);
    let start = zone.civil(after);
    let first_day = days_from_civil(start.year, start.month, start.day) - 1;
    let floor = as_utc(&start) - OVERLAP_WINDOW;
    let times = expr.times();
    let mut best: Option<i64> = None;
    for day in first_day..=first_day + SEARCH_DAYS {
        if best.is_some_and(|found| day * SECONDS_PER_DAY > found + OFFSET_WINDOW * 2) {
            break;
        }
        let (_, month, date) = civil_from_days(day);
        if !expr.matches_date(month, date, weekday(day)) {
            continue;
        }
        let midnight = day * SECONDS_PER_DAY;
        let steady = steady_offset(zone, midnight);
        for (hour, minute) in &times {
            let label = midnight + i64::from(*hour) * 3600 + i64::from(*minute) * 60;
            if label < floor {
                continue;
            }
            for moment in moments(zone, label, steady) {
                if moment * 1000 > after_ms && best.is_none_or(|found| moment < found) {
                    best = Some(moment);
                }
            }
        }
    }
    best.map(|moment| moment * 1000)
}

/// Tells the zone's offset across a local day when it does not change around it.
///
/// # Arguments
/// * `zone` - The time zone.
/// * `midnight` - The day's local midnight read as UTC seconds.
///
/// # Returns
/// The offset, or `None` when it changes near that day.
fn steady_offset(zone: &dyn LocalTime, midnight: i64) -> Option<i64> {
    let before = offset(zone, midnight - OFFSET_WINDOW);
    let middle = offset(zone, midnight + SECONDS_PER_DAY / 2);
    let after = offset(zone, midnight + SECONDS_PER_DAY + OFFSET_WINDOW);
    (before == middle && middle == after).then_some(before)
}

/// Finds the moments that show a wall-clock time.
///
/// # Arguments
/// * `zone` - The time zone.
/// * `label` - The local time read as UTC seconds.
/// * `steady` - The day's offset when it does not change.
///
/// # Returns
/// No moment in a skipped hour, two in a repeated one, else one.
fn moments(zone: &dyn LocalTime, label: i64, steady: Option<i64>) -> Vec<i64> {
    if let Some(offset) = steady {
        return vec![label - offset];
    }
    let mut found: Vec<i64> = Vec::new();
    for probe in [label - OFFSET_WINDOW, label, label + OFFSET_WINDOW] {
        let moment = label - offset(zone, probe);
        if as_utc(&zone.civil(moment)) == label && !found.contains(&moment) {
            found.push(moment);
        }
    }
    found.sort_unstable();
    found
}

/// Counts the fire times in a span.
///
/// # Arguments
/// * `timing` - The schedule.
/// * `from_ms` - The start, excluded.
/// * `to_ms` - The end, included.
/// * `zone` - The user's time zone.
///
/// # Returns
/// How many fires fell in `(from, to]`, at most 1000.
pub fn missed(timing: &Timing, from_ms: i64, to_ms: i64, zone: &dyn LocalTime) -> u32 {
    if to_ms <= from_ms {
        return 0;
    }
    if let Timing::Every {
        interval_ms,
        anchor_ms,
    } = timing
    {
        let periods = |at: i64| (at - anchor_ms).div_euclid(*interval_ms).max(0);
        let count = periods(to_ms) - periods(from_ms);
        return u32::try_from(count.min(i64::from(MAX_MISSED))).unwrap_or(MAX_MISSED);
    }
    let mut count = 0;
    let mut at = from_ms;
    while count < MAX_MISSED {
        match next_fire(timing, at, zone) {
            Some(fire) if fire <= to_ms => {
                count += 1;
                at = fire;
            }
            _ => break,
        }
    }
    count
}

/// Says when a coming moment is, relative to now, in the user's wall-clock time.
///
/// # Arguments
/// * `language` - The display language.
/// * `now` - The current local date and time.
/// * `at` - The moment's local date and time.
///
/// # Returns
/// Text such as `today 14:30`, `tomorrow 09:00`, `Fri 14:30` or `Mar 3, 14:30`.
pub fn when(language: Language, now: &Civil, at: &Civil) -> String {
    const EN_DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const ES_DAYS: [&str; 7] = ["dom", "lun", "mar", "mié", "jue", "vie", "sáb"];
    const EN_MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    const ES_MONTHS: [&str; 12] = [
        "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
    ];
    let time = format!("{:02}:{:02}", at.hour, at.minute);
    let days =
        days_from_civil(at.year, at.month, at.day) - days_from_civil(now.year, now.month, now.day);
    let weekday = usize::from(at.weekday % 7);
    let month = usize::from(at.month.clamp(1, 12) - 1);
    let year = if at.year == now.year {
        String::new()
    } else {
        format!(" {}", at.year)
    };
    match (language, days) {
        (Language::En, 0) => format!("today {time}"),
        (Language::Es, 0) => format!("hoy {time}"),
        (Language::En, 1) => format!("tomorrow {time}"),
        (Language::Es, 1) => format!("mañana {time}"),
        (Language::En, 2..=6) => format!("{} {time}", EN_DAYS[weekday]),
        (Language::Es, 2..=6) => format!("{} {time}", ES_DAYS[weekday]),
        (Language::En, _) => format!("{} {}{year}, {time}", EN_MONTHS[month], at.day),
        (Language::Es, _) => format!("{} {}{year}, {time}", at.day, ES_MONTHS[month]),
    }
}

/// Describes a schedule in words.
///
/// # Arguments
/// * `schedule` - The schedule.
/// * `language` - The display language.
///
/// # Returns
/// Text such as `Every 15 minutes`, or a cron expression as written.
pub fn describe(schedule: &Schedule, language: Language) -> String {
    match schedule {
        Schedule::Off => match language {
            Language::En => "Not scheduled".to_string(),
            Language::Es => "Sin programar".to_string(),
        },
        Schedule::Cron(text) => text.trim().to_string(),
        Schedule::Every(every) => {
            let (one, many) = match (language, every.unit) {
                (Language::En, Unit::Minutes) => ("Every minute", "minutes"),
                (Language::En, Unit::Hours) => ("Every hour", "hours"),
                (Language::En, Unit::Days) => ("Every day", "days"),
                (Language::Es, Unit::Minutes) => ("Cada minuto", "minutos"),
                (Language::Es, Unit::Hours) => ("Cada hora", "horas"),
                (Language::Es, Unit::Days) => ("Cada día", "días"),
            };
            match (every.amount, language) {
                (1, _) => one.to_string(),
                (amount, Language::En) => format!("Every {amount} {many}"),
                (amount, Language::Es) => format!("Cada {amount} {many}"),
            }
        }
    }
}
