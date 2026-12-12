use rustle_core::i18n::Language;

use crate::cron::{CronError, CronField};
use crate::model::{
    MAX_COMMAND_BYTES, MAX_CWD_BYTES, MAX_DESCRIPTION_CHARS, MAX_ENV, MAX_NAME_CHARS, MAX_RETRIES,
    MAX_STEPS, Problem,
};
use crate::schedule::ScheduleError;
use crate::template::{MAX_VALUE_BYTES, ValueProblem};

/// Picks the English or the Spanish text.
///
/// # Arguments
/// * `language` - The display language.
/// * `en` - The English text.
/// * `es` - The Spanish text.
///
/// # Returns
/// The text in that language.
fn pick(language: Language, en: String, es: String) -> String {
    match language {
        Language::En => en,
        Language::Es => es,
    }
}

impl Problem {
    /// Explains the problem to the user.
    ///
    /// # Arguments
    /// * `language` - The display language.
    ///
    /// # Returns
    /// One short sentence.
    pub fn message(&self, language: Language) -> String {
        let (en, es) = match self {
            Problem::NameEmpty => (
                "Give the job a name".into(),
                "Ponle un nombre a la tarea".into(),
            ),
            Problem::NameTooLong => (
                format!("Use at most {MAX_NAME_CHARS} characters"),
                format!("Usa como máximo {MAX_NAME_CHARS} caracteres"),
            ),
            Problem::NameMultiline
            | Problem::DescriptionMultiline
            | Problem::CwdMultiline
            | Problem::DefaultMultiline(_)
            | Problem::EnvValueMultiline(_) => {
                ("Use a single line".into(), "Usa una sola línea".into())
            }
            Problem::DescriptionTooLong => (
                format!("Use at most {MAX_DESCRIPTION_CHARS} characters"),
                format!("Usa como máximo {MAX_DESCRIPTION_CHARS} caracteres"),
            ),
            Problem::NoSteps => (
                "Add at least one step".into(),
                "Añade al menos un paso".into(),
            ),
            Problem::TooManySteps => (
                format!("A job can have at most {MAX_STEPS} steps"),
                format!("Una tarea puede tener como máximo {MAX_STEPS} pasos"),
            ),
            Problem::CommandEmpty(_) => (
                "Type the command this step runs".into(),
                "Escribe el comando que ejecuta este paso".into(),
            ),
            Problem::CommandTooLong(_) => (
                format!("Use at most {MAX_COMMAND_BYTES} bytes"),
                format!("Usa como máximo {MAX_COMMAND_BYTES} bytes"),
            ),
            Problem::CommandMultiline(_) => (
                "One line: join commands with && or add a step".into(),
                "Una sola línea: une comandos con && o añade un paso".into(),
            ),
            Problem::RetriesOutOfRange(_) => (
                format!("Retry from 1 to {MAX_RETRIES} times"),
                format!("Reintenta de 1 a {MAX_RETRIES} veces"),
            ),
            Problem::SecretInSingleQuotes(_) => (
                "A secret inside single quotes is not filled in; use double quotes".into(),
                "Un secreto entre comillas simples no se rellena; usa comillas dobles".into(),
            ),
            Problem::DefaultTooLong(_) | Problem::EnvValueTooLong(_) => (
                format!("Use at most {MAX_VALUE_BYTES} bytes"),
                format!("Usa como máximo {MAX_VALUE_BYTES} bytes"),
            ),
            Problem::TooManyEnv => (
                format!("Use at most {MAX_ENV} variables"),
                format!("Usa como máximo {MAX_ENV} variables"),
            ),
            Problem::EnvNameEmpty(_) => (
                "Give the variable a name".into(),
                "Ponle un nombre a la variable".into(),
            ),
            Problem::EnvNameInvalid(_) => (
                "Use letters, digits and _, not starting with a digit".into(),
                "Usa letras, números y _, sin empezar por un número".into(),
            ),
            Problem::EnvNameReserved(_) => (
                "Rustle sets this variable itself".into(),
                "Rustle define esta variable por su cuenta".into(),
            ),
            Problem::EnvNameDuplicate(_) => (
                "This variable is already in the list".into(),
                "Esta variable ya está en la lista".into(),
            ),
            Problem::CwdTooLong => (
                format!("Use at most {MAX_CWD_BYTES} bytes"),
                format!("Usa como máximo {MAX_CWD_BYTES} bytes"),
            ),
            Problem::CwdRelative => (
                "Use a full path, starting with / or ~".into(),
                "Usa una ruta completa, que empiece por / o ~".into(),
            ),
            Problem::SecretInCwd => (
                "A secret can't be used in the folder".into(),
                "Un secreto no puede usarse en la carpeta".into(),
            ),
            Problem::Schedule(error) => return error.message(language),
            Problem::ScheduleNeedsDefault(_) => (
                "A scheduled job needs a default for every variable".into(),
                "Una tarea programada necesita un valor por defecto en cada variable".into(),
            ),
            Problem::ScheduleWithSecret => (
                "A job with a secret can't be scheduled yet".into(),
                "Una tarea con un secreto aún no se puede programar".into(),
            ),
        };
        pick(language, en, es)
    }
}

impl ValueProblem {
    /// Explains why a typed value cannot be used.
    ///
    /// # Arguments
    /// * `language` - The display language.
    ///
    /// # Returns
    /// One short sentence.
    pub fn message(self, language: Language) -> String {
        let (en, es) = match self {
            ValueProblem::Empty => ("Type a value".into(), "Escribe un valor".into()),
            ValueProblem::TooLong => (
                format!("Use at most {MAX_VALUE_BYTES} bytes"),
                format!("Usa como máximo {MAX_VALUE_BYTES} bytes"),
            ),
            ValueProblem::Multiline => ("Use a single line".into(), "Usa una sola línea".into()),
        };
        pick(language, en, es)
    }
}

impl ScheduleError {
    /// Explains why the schedule cannot be used.
    ///
    /// # Arguments
    /// * `language` - The display language.
    ///
    /// # Returns
    /// One short sentence.
    pub fn message(&self, language: Language) -> String {
        match self {
            ScheduleError::Interval => pick(
                language,
                "Use an interval from 1 minute to 365 days".into(),
                "Usa un intervalo de 1 minuto a 365 días".into(),
            ),
            ScheduleError::Cron(error) => error.message(language),
        }
    }
}

impl CronField {
    /// Names the field.
    ///
    /// # Arguments
    /// * `language` - The display language.
    ///
    /// # Returns
    /// The field's name in lower case.
    pub fn name(self, language: Language) -> &'static str {
        match (self, language) {
            (CronField::Minute, Language::En) => "minute",
            (CronField::Hour, Language::En) => "hour",
            (CronField::DayOfMonth, Language::En) => "day of month",
            (CronField::Month, Language::En) => "month",
            (CronField::DayOfWeek, Language::En) => "day of week",
            (CronField::Minute, Language::Es) => "minuto",
            (CronField::Hour, Language::Es) => "hora",
            (CronField::DayOfMonth, Language::Es) => "día del mes",
            (CronField::Month, Language::Es) => "mes",
            (CronField::DayOfWeek, Language::Es) => "día de la semana",
        }
    }
}

impl CronError {
    /// Explains what is wrong with the expression.
    ///
    /// # Arguments
    /// * `language` - The display language.
    ///
    /// # Returns
    /// One short sentence.
    pub fn message(&self, language: Language) -> String {
        let (en, es) = match self {
            CronError::Empty => (
                "Type a cron expression".into(),
                "Escribe una expresión cron".into(),
            ),
            CronError::FieldCount(count) => (
                format!("Use 5 fields: minute hour day month weekday (found {count})"),
                format!("Usa 5 campos: minuto hora día mes día-de-la-semana (hay {count})"),
            ),
            CronError::SecondsField => (
                "Seconds are not supported; use 5 fields".into(),
                "Los segundos no están soportados; usa 5 campos".into(),
            ),
            CronError::Reboot => (
                "@reboot is not supported; jobs run only while Rustle is open".into(),
                "@reboot no está soportado; las tareas solo se ejecutan con Rustle abierto".into(),
            ),
            CronError::UnknownMacro(text) => (
                format!(
                    "Unknown shortcut {text}; use @hourly, @daily, @weekly, @monthly or @yearly"
                ),
                format!(
                    "Atajo desconocido {text}; usa @hourly, @daily, @weekly, @monthly o @yearly"
                ),
            ),
            CronError::Last => (
                "L (last day) is not supported".into(),
                "L (último día) no está soportado".into(),
            ),
            CronError::NearestWeekday => (
                "W (nearest weekday) is not supported".into(),
                "W (día laborable más cercano) no está soportado".into(),
            ),
            CronError::NthWeekday => (
                "# (nth weekday of the month) is not supported".into(),
                "# (enésimo día de la semana del mes) no está soportado".into(),
            ),
            CronError::AnyValue => (
                "? is not supported; use *".into(),
                "? no está soportado; usa *".into(),
            ),
            CronError::BadValue { field, text } => (
                format!("“{text}” is not a valid {}", field.name(Language::En)),
                format!(
                    "“{text}” no es un valor válido de {}",
                    field.name(Language::Es)
                ),
            ),
            CronError::OutOfRange { field, value } => (
                format!(
                    "{value} is out of range for the {}",
                    field.name(Language::En)
                ),
                format!(
                    "{value} está fuera de rango para el campo {}",
                    field.name(Language::Es)
                ),
            ),
            CronError::BadRange { field, text } => (
                format!(
                    "The {} range {text} goes backwards",
                    field.name(Language::En)
                ),
                format!(
                    "El rango {text} del campo {} va hacia atrás",
                    field.name(Language::Es)
                ),
            ),
            CronError::ZeroStep(field) => (
                format!("The {} step must be at least 1", field.name(Language::En)),
                format!(
                    "El paso del campo {} debe ser al menos 1",
                    field.name(Language::Es)
                ),
            ),
            CronError::NeverFires => (
                "This expression never runs; check the day and the month".into(),
                "Esta expresión nunca se ejecuta; revisa el día y el mes".into(),
            ),
        };
        pick(language, en, es)
    }
}
