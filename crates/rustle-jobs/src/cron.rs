use crate::calendar::days_in_month;

const MONTH_NAMES: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const WEEKDAY_NAMES: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
const LEAP_YEAR: i32 = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CronField {
    Minute,
    Hour,
    DayOfMonth,
    Month,
    DayOfWeek,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CronError {
    Empty,
    FieldCount(usize),
    SecondsField,
    Reboot,
    UnknownMacro(String),
    Last,
    NearestWeekday,
    NthWeekday,
    AnyValue,
    BadValue { field: CronField, text: String },
    OutOfRange { field: CronField, value: u32 },
    BadRange { field: CronField, text: String },
    ZeroStep(CronField),
    NeverFires,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronExpr {
    minutes: u64,
    hours: u32,
    days: u32,
    months: u16,
    weekdays: u8,
    any_day: bool,
    any_weekday: bool,
}

#[derive(Debug, Clone, Copy)]
struct Spec {
    field: CronField,
    min: u32,
    max: u32,
    names: &'static [&'static str],
    first_name: u32,
}

const SPECS: [Spec; 5] = [
    Spec {
        field: CronField::Minute,
        min: 0,
        max: 59,
        names: &[],
        first_name: 0,
    },
    Spec {
        field: CronField::Hour,
        min: 0,
        max: 23,
        names: &[],
        first_name: 0,
    },
    Spec {
        field: CronField::DayOfMonth,
        min: 1,
        max: 31,
        names: &[],
        first_name: 0,
    },
    Spec {
        field: CronField::Month,
        min: 1,
        max: 12,
        names: &MONTH_NAMES,
        first_name: 1,
    },
    Spec {
        field: CronField::DayOfWeek,
        min: 0,
        max: 7,
        names: &WEEKDAY_NAMES,
        first_name: 0,
    },
];

impl CronExpr {
    /// Parses a five-field cron expression or one of the `@` macros.
    ///
    /// # Arguments
    /// * `text` - The expression: minute, hour, day of month, month, day of week.
    ///
    /// # Returns
    /// The expression.
    ///
    /// # Errors
    /// The first thing wrong with it, including forms Rustle does not support and expressions that never fire.
    pub fn parse(text: &str) -> Result<Self, CronError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(CronError::Empty);
        }
        let expanded = if text.starts_with('@') {
            macro_fields(text)?
        } else {
            text
        };
        let fields: Vec<&str> = expanded.split_whitespace().collect();
        match fields.len() {
            5 => {}
            6 | 7 => return Err(CronError::SecondsField),
            count => return Err(CronError::FieldCount(count)),
        }
        let mut masks = [0u64; 5];
        let mut stars = [false; 5];
        for (index, (field, spec)) in fields.iter().zip(SPECS).enumerate() {
            masks[index] = parse_field(field, spec)?;
            stars[index] = field.starts_with('*');
        }
        let weekdays = (masks[4] | (masks[4] >> 7)) & 0x7f;
        let expr = Self {
            minutes: masks[0],
            hours: u32::try_from(masks[1]).unwrap_or(0),
            days: u32::try_from(masks[2]).unwrap_or(0),
            months: u16::try_from(masks[3]).unwrap_or(0),
            weekdays: u8::try_from(weekdays).unwrap_or(0),
            any_day: stars[2],
            any_weekday: stars[4],
        };
        if expr.can_fire() {
            Ok(expr)
        } else {
            Err(CronError::NeverFires)
        }
    }

    /// Tells whether the expression fires on a date.
    ///
    /// # Arguments
    /// * `month` - The month, 1 to 12.
    /// * `day` - The day of the month.
    /// * `weekday` - 0 for Sunday through 6 for Saturday.
    ///
    /// # Returns
    /// True when the month matches and the days match by the Vixie rule.
    pub fn matches_date(&self, month: u8, day: u8, weekday: u8) -> bool {
        let by_day = self.days & (1 << day) != 0;
        let by_weekday = self.weekdays & (1 << weekday) != 0;
        let days_match = if self.any_day || self.any_weekday {
            by_day && by_weekday
        } else {
            by_day || by_weekday
        };
        self.months & (1 << month) != 0 && days_match
    }

    /// Lists the times of day the expression fires at.
    ///
    /// # Returns
    /// Hour and minute pairs in order.
    pub fn times(&self) -> Vec<(u8, u8)> {
        (0..24u8)
            .filter(|hour| self.hours & (1 << hour) != 0)
            .flat_map(|hour| {
                (0..60u8)
                    .filter(|minute| self.minutes & (1 << minute) != 0)
                    .map(move |minute| (hour, minute))
            })
            .collect()
    }

    /// Tells whether some date of some year matches.
    ///
    /// # Returns
    /// False for expressions such as February 30.
    fn can_fire(&self) -> bool {
        if self.any_day || !self.any_weekday {
            return true;
        }
        (1..=12u8).any(|month| {
            self.months & (1 << month) != 0
                && (1..=days_in_month(LEAP_YEAR, month)).any(|day| self.days & (1 << day) != 0)
        })
    }
}

/// Expands an `@` macro into its five fields.
///
/// # Arguments
/// * `text` - The macro.
///
/// # Returns
/// The fields it stands for.
///
/// # Errors
/// `Reboot` for `@reboot`, else `UnknownMacro`.
fn macro_fields(text: &str) -> Result<&'static str, CronError> {
    match text.to_ascii_lowercase().as_str() {
        "@hourly" => Ok("0 * * * *"),
        "@daily" | "@midnight" => Ok("0 0 * * *"),
        "@weekly" => Ok("0 0 * * 0"),
        "@monthly" => Ok("0 0 1 * *"),
        "@yearly" | "@annually" => Ok("0 0 1 1 *"),
        "@reboot" => Err(CronError::Reboot),
        _ => Err(CronError::UnknownMacro(text.to_string())),
    }
}

/// Parses one field into a bit mask of the values it allows.
///
/// # Arguments
/// * `text` - The field.
/// * `spec` - Its range and names.
///
/// # Returns
/// Bit `n` set for each allowed value `n`.
///
/// # Errors
/// The first item that cannot be read.
fn parse_field(text: &str, spec: Spec) -> Result<u64, CronError> {
    let mut mask = 0u64;
    for item in text.split(',') {
        mask |= parse_item(item, spec).map_err(|error| classify(item, error))?;
    }
    Ok(mask)
}

/// Parses one list item: `*`, a value, a range, each with an optional step.
///
/// # Arguments
/// * `item` - The item.
/// * `spec` - The field's range and names.
///
/// # Returns
/// The bit mask of its values.
///
/// # Errors
/// What is wrong with the item.
fn parse_item(item: &str, spec: Spec) -> Result<u64, CronError> {
    let bad = || CronError::BadValue {
        field: spec.field,
        text: item.to_string(),
    };
    let (range, step) = match item.split_once('/') {
        Some((range, step)) => {
            let step: u32 = step.parse().map_err(|_| bad())?;
            if step == 0 {
                return Err(CronError::ZeroStep(spec.field));
            }
            (range, step)
        }
        None => (item, 1),
    };
    let (low, high) = if range == "*" {
        (spec.min, spec.max)
    } else if let Some((low, high)) = range.split_once('-') {
        let (low, high) = (
            value(low, spec).ok_or_else(bad)?,
            value(high, spec).ok_or_else(bad)?,
        );
        if low > high {
            return Err(CronError::BadRange {
                field: spec.field,
                text: item.to_string(),
            });
        }
        (low, high)
    } else {
        let low = value(range, spec).ok_or_else(bad)?;
        (low, if item.contains('/') { spec.max } else { low })
    };
    for bound in [low, high] {
        if bound < spec.min || bound > spec.max {
            return Err(CronError::OutOfRange {
                field: spec.field,
                value: bound,
            });
        }
    }
    let step = usize::try_from(step).unwrap_or(usize::MAX);
    Ok((low..=high)
        .step_by(step)
        .fold(0, |mask, bit| mask | (1 << bit)))
}

/// Reads a number or a name.
///
/// # Arguments
/// * `text` - The value.
/// * `spec` - The field's names.
///
/// # Returns
/// The number, or `None` when it is neither.
fn value(text: &str, spec: Spec) -> Option<u32> {
    if !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()) {
        return text.parse().ok();
    }
    let lower = text.to_ascii_lowercase();
    let index = spec.names.iter().position(|name| *name == lower)?;
    u32::try_from(index)
        .ok()
        .map(|index| index + spec.first_name)
}

/// Replaces a generic error with the unsupported form the item uses, if any.
///
/// # Arguments
/// * `item` - The item that failed.
/// * `error` - The error found.
///
/// # Returns
/// The error to report.
fn classify(item: &str, error: CronError) -> CronError {
    if !matches!(error, CronError::BadValue { .. }) {
        return error;
    }
    let upper = item.to_ascii_uppercase();
    let numeric = |text: &str| text.is_empty() || text.bytes().all(|byte| byte.is_ascii_digit());
    if upper.contains('#') {
        CronError::NthWeekday
    } else if upper.contains('?') {
        CronError::AnyValue
    } else if upper == "LW" || upper.strip_suffix('L').is_some_and(numeric) {
        CronError::Last
    } else if upper.strip_suffix('W').is_some_and(numeric) {
        CronError::NearestWeekday
    } else {
        error
    }
}
