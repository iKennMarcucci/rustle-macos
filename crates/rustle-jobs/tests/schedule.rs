#![allow(clippy::unwrap_used, clippy::expect_used)]

use rustle_core::i18n::Language;
use rustle_jobs::{
    Civil, CronError, CronExpr, CronField, Every, FixedOffset, LocalTime, MAX_MISSED, Schedule,
    Timing, Unit, civil_utc, describe, missed, next_fire, when,
};

const HOUR: i64 = 3600;
const UTC: FixedOffset = FixedOffset(0);

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn utc(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> i64 {
    (days_from_civil(year, month, day) * 86_400 + hour * HOUR + minute * 60) * 1000
}

struct NewYork;

impl LocalTime for NewYork {
    fn civil(&self, unix: i64) -> Civil {
        let spring = utc(2026, 3, 8, 7, 0) / 1000;
        let fall = utc(2026, 11, 1, 6, 0) / 1000;
        let offset = if (spring..fall).contains(&unix) {
            -4 * HOUR
        } else {
            -5 * HOUR
        };
        civil_utc(unix + offset)
    }
}

fn cron(text: &str) -> Timing {
    Timing::Cron(CronExpr::parse(text).unwrap())
}

fn next(text: &str, after_ms: i64, zone: &dyn LocalTime) -> i64 {
    next_fire(&cron(text), after_ms, zone).unwrap()
}

#[test]
fn fields_accept_lists_ranges_steps_and_names() {
    let same = |a: &str, b: &str| {
        assert_eq!(
            CronExpr::parse(a).unwrap(),
            CronExpr::parse(b).unwrap(),
            "{a} vs {b}"
        );
    };
    same("0 0 * * 7", "0 0 * * 0");
    same("0 0 * * sun", "0 0 * * 0");
    same("0 0 * JAN-mar mon-FRI", "0 0 * 1-3 1-5");
    same("5/15 * * * *", "5-59/15 * * * *");
    same("5,20,35,50 * * * *", "5-59/15 * * * *");
    same("0 0 * * 5-7", "0 0 * * 0,5,6");
    same("@hourly", "0 * * * *");
    same("@DAILY", "0 0 * * *");
    same("@midnight", "0 0 * * *");
    same("@weekly", "0 0 * * 0");
    same("@monthly", "0 0 1 * *");
    same("@yearly", "0 0 1 1 *");
    same("@annually", "0 0 1 1 *");
    same("  0   9 * * 1-5 ", "0 9 * * 1-5");
    assert!(CronExpr::parse("0 0 30 2 1").is_ok());
    assert!(CronExpr::parse("0 0 29 2 *").is_ok());
}

#[test]
fn every_unsupported_form_has_its_own_error() {
    let cases = [
        ("", CronError::Empty),
        ("   ", CronError::Empty),
        ("* * *", CronError::FieldCount(3)),
        ("* * * * * * * *", CronError::FieldCount(8)),
        ("0 * * * * *", CronError::SecondsField),
        ("0 0 * * * * 2026", CronError::SecondsField),
        ("@reboot", CronError::Reboot),
        ("@often", CronError::UnknownMacro("@often".to_string())),
        ("0 0 L * *", CronError::Last),
        ("0 0 * * 5L", CronError::Last),
        ("0 0 LW * *", CronError::Last),
        ("0 0 15W * *", CronError::NearestWeekday),
        ("0 0 * * 5#3", CronError::NthWeekday),
        ("0 0 ? * *", CronError::AnyValue),
        ("*/0 * * * *", CronError::ZeroStep(CronField::Minute)),
        ("0 0 31 2 *", CronError::NeverFires),
        ("0 0 31 4,6,9,11 *", CronError::NeverFires),
    ];
    for (text, error) in cases {
        assert_eq!(CronExpr::parse(text), Err(error), "{text}");
    }
}

#[test]
fn values_out_of_range_or_unreadable_name_their_field() {
    let range = |field, value| CronError::OutOfRange { field, value };
    let cases = [
        ("60 * * * *", range(CronField::Minute, 60)),
        ("0 24 * * *", range(CronField::Hour, 24)),
        ("0 0 0 * *", range(CronField::DayOfMonth, 0)),
        ("0 0 32 * *", range(CronField::DayOfMonth, 32)),
        ("0 0 * 13 *", range(CronField::Month, 13)),
        ("0 0 * * 8", range(CronField::DayOfWeek, 8)),
        (
            "0 0 * * 5-1",
            CronError::BadRange {
                field: CronField::DayOfWeek,
                text: "5-1".to_string(),
            },
        ),
        (
            "x * * * *",
            CronError::BadValue {
                field: CronField::Minute,
                text: "x".to_string(),
            },
        ),
        (
            "0 0 * foo *",
            CronError::BadValue {
                field: CronField::Month,
                text: "foo".to_string(),
            },
        ),
        (
            "0 0 1, * *",
            CronError::BadValue {
                field: CronField::DayOfMonth,
                text: String::new(),
            },
        ),
        (
            "0 0 * * mon-",
            CronError::BadValue {
                field: CronField::DayOfWeek,
                text: "mon-".to_string(),
            },
        ),
        (
            "-5 * * * *",
            CronError::BadValue {
                field: CronField::Minute,
                text: "-5".to_string(),
            },
        ),
    ];
    for (text, error) in cases {
        assert_eq!(CronExpr::parse(text), Err(error), "{text}");
    }
}

#[test]
fn the_next_fire_is_the_next_matching_minute_after_the_moment() {
    let now = utc(2026, 12, 11, 10, 7) + 30_000;
    assert_eq!(next("*/15 * * * *", now, &UTC), utc(2026, 12, 11, 10, 15));
    assert_eq!(next("* * * * *", now, &UTC), utc(2026, 12, 11, 10, 8));
    let friday_nine = utc(2026, 12, 11, 9, 0);
    assert_eq!(next("0 9 * * 1-5", friday_nine - 1, &UTC), friday_nine);
    assert_eq!(
        next("0 9 * * 1-5", friday_nine, &UTC),
        utc(2026, 12, 14, 9, 0)
    );
    assert_eq!(next("@hourly", now, &UTC), utc(2026, 12, 11, 11, 0));
}

#[test]
fn the_next_fire_crosses_month_and_year_ends_and_finds_leap_days() {
    assert_eq!(
        next("59 23 31 12 *", utc(2026, 12, 31, 23, 59), &UTC),
        utc(2027, 12, 31, 23, 59)
    );
    assert_eq!(
        next("0 0 1 * *", utc(2026, 12, 15, 0, 0), &UTC),
        utc(2027, 1, 1, 0, 0)
    );
    assert_eq!(
        next("0 0 29 2 *", utc(2026, 3, 1, 0, 0), &UTC),
        utc(2028, 2, 29, 0, 0)
    );
    assert_eq!(
        next("0 0 31 * *", utc(2027, 4, 1, 0, 0), &UTC),
        utc(2027, 5, 31, 0, 0)
    );
}

#[test]
fn days_of_month_and_week_follow_the_vixie_rule() {
    let friday = utc(2026, 12, 11, 0, 0);
    assert_eq!(next("0 0 13 * 5", friday, &UTC), utc(2026, 12, 13, 0, 0));
    assert_eq!(next("0 0 13 * *", friday, &UTC), utc(2026, 12, 13, 0, 0));
    assert_eq!(next("0 0 * * 5", friday, &UTC), utc(2026, 12, 18, 0, 0));
    assert_eq!(next("0 0 */2 * 5", friday, &UTC), utc(2026, 12, 25, 0, 0));
    assert_eq!(next("0 0 1-7 * */7", friday, &UTC), utc(2027, 1, 3, 0, 0));
}

#[test]
fn local_time_comes_from_the_zone() {
    let india = FixedOffset(5 * HOUR + 30 * 60);
    assert_eq!(
        next("0 9 * * *", utc(2026, 12, 11, 0, 0), &india),
        utc(2026, 12, 11, 3, 30)
    );
    let samoa = FixedOffset(13 * HOUR);
    assert_eq!(
        next("0 0 * * *", utc(2026, 12, 11, 12, 0), &samoa),
        utc(2026, 12, 12, 11, 0)
    );
}

#[test]
fn a_time_skipped_by_daylight_saving_does_not_fire() {
    let midnight = utc(2026, 3, 8, 5, 0);
    assert_eq!(
        next("30 2 * * *", midnight, &NewYork),
        utc(2026, 3, 9, 6, 30)
    );
    assert_eq!(next("0 3 * * *", midnight, &NewYork), utc(2026, 3, 8, 7, 0));
    assert_eq!(
        next("* * * * *", utc(2026, 3, 8, 6, 59), &NewYork),
        utc(2026, 3, 8, 7, 0)
    );
}

#[test]
fn a_repeated_hour_fires_twice() {
    let midnight = utc(2026, 11, 1, 4, 0);
    let first = next("30 1 * * *", midnight, &NewYork);
    assert_eq!(first, utc(2026, 11, 1, 5, 30));
    let second = next("30 1 * * *", first, &NewYork);
    assert_eq!(second, utc(2026, 11, 1, 6, 30));
    assert_eq!(
        next("30 1 * * *", second, &NewYork),
        utc(2026, 11, 2, 6, 30)
    );
    assert_eq!(
        missed(
            &cron("*/30 * * * *"),
            midnight,
            utc(2026, 11, 1, 8, 0),
            &NewYork
        ),
        8
    );
}

#[test]
fn every_fires_on_its_anchor_grid() {
    let anchor = utc(2026, 12, 11, 10, 3) + 1234;
    let timing = Schedule::Every(Every {
        amount: 15,
        unit: Unit::Minutes,
        anchor_ms: anchor,
    })
    .timing()
    .unwrap()
    .unwrap();
    let period = 15 * 60_000;
    assert_eq!(
        next_fire(&timing, anchor - 10 * period, &UTC),
        Some(anchor + period)
    );
    assert_eq!(next_fire(&timing, anchor, &UTC), Some(anchor + period));
    assert_eq!(
        next_fire(&timing, anchor + period, &UTC),
        Some(anchor + 2 * period)
    );
    assert_eq!(
        next_fire(&timing, anchor + period + 1, &UTC),
        Some(anchor + 2 * period)
    );
    assert_eq!(missed(&timing, anchor, anchor + 4 * period, &UTC), 4);
    assert_eq!(
        missed(&timing, anchor - period, anchor + period - 1, &UTC),
        0
    );
    assert_eq!(missed(&timing, anchor + period, anchor + period, &UTC), 0);
    assert_eq!(Schedule::Off.timing(), Ok(None));
}

#[test]
fn missed_counts_fires_in_the_span_up_to_the_cap() {
    let start = utc(2026, 12, 1, 0, 0);
    assert_eq!(
        missed(&cron("0 * * * *"), start, start + 3 * HOUR * 1000, &UTC),
        3
    );
    assert_eq!(missed(&cron("0 * * * *"), start - 1, start, &UTC), 1);
    assert_eq!(
        missed(
            &cron("* * * * *"),
            start,
            start + 30 * 24 * HOUR * 1000,
            &UTC
        ),
        MAX_MISSED
    );
    let every_minute = Timing::Every {
        interval_ms: 60_000,
        anchor_ms: start,
    };
    assert_eq!(
        missed(&every_minute, start, start + 365 * 24 * HOUR * 1000, &UTC),
        MAX_MISSED
    );
    assert_eq!(missed(&cron("* * * * *"), start, start - 1, &UTC), 0);
}

#[test]
fn schedules_are_described_in_both_languages() {
    let every = |amount, unit| {
        Schedule::Every(Every {
            amount,
            unit,
            anchor_ms: 0,
        })
    };
    let cases = [
        (
            every(15, Unit::Minutes),
            "Every 15 minutes",
            "Cada 15 minutos",
        ),
        (every(1, Unit::Minutes), "Every minute", "Cada minuto"),
        (every(1, Unit::Hours), "Every hour", "Cada hora"),
        (every(6, Unit::Hours), "Every 6 hours", "Cada 6 horas"),
        (every(1, Unit::Days), "Every day", "Cada día"),
        (every(2, Unit::Days), "Every 2 days", "Cada 2 días"),
        (Schedule::Off, "Not scheduled", "Sin programar"),
        (
            Schedule::Cron(" 0 9 * * 1-5 ".to_string()),
            "0 9 * * 1-5",
            "0 9 * * 1-5",
        ),
    ];
    for (schedule, en, es) in cases {
        assert_eq!(describe(&schedule, Language::En), en);
        assert_eq!(describe(&schedule, Language::Es), es);
    }
}

#[test]
fn coming_moments_read_relative_to_today() {
    let now = civil_utc(utc(2026, 12, 11, 22, 5) / 1000);
    let at = |year, month, day, hour, minute| civil_utc(utc(year, month, day, hour, minute) / 1000);
    let cases = [
        (at(2026, 12, 11, 23, 30), "today 23:30", "hoy 23:30"),
        (at(2026, 12, 12, 9, 0), "tomorrow 09:00", "mañana 09:00"),
        (at(2026, 12, 15, 14, 30), "Tue 14:30", "mar 14:30"),
        (at(2026, 12, 17, 7, 5), "Thu 07:05", "jue 07:05"),
        (at(2026, 12, 18, 7, 5), "Dec 18, 07:05", "18 dic, 07:05"),
        (
            at(2027, 1, 4, 0, 0),
            "Jan 4 2027, 00:00",
            "4 ene 2027, 00:00",
        ),
    ];
    for (moment, en, es) in cases {
        assert_eq!(when(Language::En, &now, &moment), en);
        assert_eq!(when(Language::Es, &now, &moment), es);
    }
    let late = civil_utc(utc(2026, 12, 31, 23, 50) / 1000);
    let new_year = civil_utc(utc(2027, 1, 1, 0, 10) / 1000);
    assert_eq!(when(Language::En, &late, &new_year), "tomorrow 00:10");
}
