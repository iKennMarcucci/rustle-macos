use crate::i18n::Language;

const KIB: f64 = 1024.0;
const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;

/// Formats a byte count with one decimal above a kilobyte.
///
/// # Arguments
/// * `language` - Picks the decimal separator.
/// * `bytes` - The size.
///
/// # Returns
/// Text such as `512 B`, `12 KB` or `1.5 MB` (`1,5 MB` in Spanish).
pub fn size(language: Language, bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / KIB;
    let mut unit = 0;
    while value >= KIB - 0.5 && unit + 1 < UNITS.len() {
        value /= KIB;
        unit += 1;
    }
    let text = if value >= 100.0 || value.fract() < 0.05 || value.fract() >= 0.95 {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    };
    let text = match language {
        Language::En => text,
        Language::Es => text.replace('.', ","),
    };
    format!("{text} {}", UNITS[unit])
}

/// Describes how long ago something happened.
///
/// # Arguments
/// * `language` - The display language.
/// * `now_ms` - The current time in Unix milliseconds.
/// * `then_ms` - The moment in Unix milliseconds.
///
/// # Returns
/// Text such as `just now`, `5 min ago`, `3 h ago` or `2 d ago`.
pub fn ago(language: Language, now_ms: i64, then_ms: i64) -> String {
    let elapsed = now_ms.saturating_sub(then_ms).max(0);
    let amount = if elapsed < MINUTE_MS {
        None
    } else if elapsed < HOUR_MS {
        Some(format!("{} min", elapsed / MINUTE_MS))
    } else if elapsed < DAY_MS {
        Some(format!("{} h", elapsed / HOUR_MS))
    } else {
        Some(format!("{} d", elapsed / DAY_MS))
    };
    match (language, amount) {
        (Language::En, None) => "just now".to_string(),
        (Language::Es, None) => "ahora".to_string(),
        (Language::En, Some(amount)) => format!("{amount} ago"),
        (Language::Es, Some(amount)) => format!("hace {amount}"),
    }
}

/// Counts commands in words.
///
/// # Arguments
/// * `language` - The display language.
/// * `count` - How many.
///
/// # Returns
/// Text such as `1 command` or `14 comandos`.
pub fn commands(language: Language, count: u64) -> String {
    match (language, count) {
        (Language::En, 1) => "1 command".to_string(),
        (Language::En, _) => format!("{count} commands"),
        (Language::Es, 1) => "1 comando".to_string(),
        (Language::Es, _) => format!("{count} comandos"),
    }
}

/// Counts job steps in words.
///
/// # Arguments
/// * `language` - The display language.
/// * `count` - How many.
///
/// # Returns
/// Text such as `1 step` or `3 pasos`.
pub fn steps(language: Language, count: usize) -> String {
    match (language, count) {
        (Language::En, 1) => "1 step".to_string(),
        (Language::En, _) => format!("{count} steps"),
        (Language::Es, 1) => "1 paso".to_string(),
        (Language::Es, _) => format!("{count} pasos"),
    }
}

/// Names a step by its position.
///
/// # Arguments
/// * `language` - The display language.
/// * `number` - The position, counted from 1.
///
/// # Returns
/// Text such as `Step 2` or `Paso 2`.
pub fn step_title(language: Language, number: usize) -> String {
    match language {
        Language::En => format!("Step {number}"),
        Language::Es => format!("Paso {number}"),
    }
}

/// Names the copy a duplicated job starts as.
///
/// # Arguments
/// * `language` - The display language.
/// * `name` - The original job's name.
///
/// # Returns
/// Text such as `Deploy copy` or `Deploy (copia)`.
pub fn job_copy(language: Language, name: &str) -> String {
    match language {
        Language::En => format!("{name} copy"),
        Language::Es => format!("{name} (copia)"),
    }
}

/// Says which step of a run is going.
///
/// # Arguments
/// * `language` - The display language.
/// * `step` - The step, counted from 1.
/// * `total` - How many steps the run has.
///
/// # Returns
/// Text such as `Step 2/5` or `Paso 2/5`.
pub fn step_progress(language: Language, step: usize, total: usize) -> String {
    match language {
        Language::En => format!("Step {step}/{total}"),
        Language::Es => format!("Paso {step}/{total}"),
    }
}

/// Says that a run is paused and where.
///
/// # Arguments
/// * `language` - The display language.
/// * `step` - The step, counted from 1.
/// * `total` - How many steps the run has.
///
/// # Returns
/// Text such as `Paused · step 2/5` or `En pausa · paso 2/5`.
pub fn paused_at(language: Language, step: usize, total: usize) -> String {
    match language {
        Language::En => format!("Paused · step {step}/{total}"),
        Language::Es => format!("En pausa · paso {step}/{total}"),
    }
}

/// Says when a failed step runs again.
///
/// # Arguments
/// * `language` - The display language.
/// * `seconds` - Whole seconds left, at least 1.
///
/// # Returns
/// Text such as `Retrying in 1 s` or `Reintento en 1 s`.
pub fn retrying_in(language: Language, seconds: u64) -> String {
    let seconds = seconds.max(1);
    match language {
        Language::En => format!("Retrying in {seconds} s"),
        Language::Es => format!("Reintento en {seconds} s"),
    }
}

/// Says at which step a run failed.
///
/// # Arguments
/// * `language` - The display language.
/// * `step` - The step, counted from 1.
///
/// # Returns
/// Text such as `Failed at step 3` or `Falló en el paso 3`.
pub fn failed_at(language: Language, step: usize) -> String {
    match language {
        Language::En => format!("Failed at step {step}"),
        Language::Es => format!("Falló en el paso {step}"),
    }
}

/// Announces that a job's run succeeded.
///
/// # Arguments
/// * `language` - The display language.
/// * `name` - The job's name.
///
/// # Returns
/// Text such as `Deploy finished` or `Deploy terminó`.
pub fn job_finished(language: Language, name: &str) -> String {
    match language {
        Language::En => format!("{name} finished"),
        Language::Es => format!("{name} terminó"),
    }
}

/// Announces that a job's run ended after steps that were allowed to fail did.
///
/// # Arguments
/// * `language` - The display language.
/// * `name` - The job's name.
///
/// # Returns
/// Text such as `Deploy finished with failures` or `Deploy terminó con fallos`.
pub fn job_finished_with_failures(language: Language, name: &str) -> String {
    match language {
        Language::En => format!("{name} finished with failures"),
        Language::Es => format!("{name} terminó con fallos"),
    }
}

/// Announces that a job's run failed.
///
/// # Arguments
/// * `language` - The display language.
/// * `name` - The job's name.
/// * `step` - The failed step, counted from 1.
///
/// # Returns
/// Text such as `Deploy failed at step 3` or `Deploy falló en el paso 3`.
pub fn job_failed_at(language: Language, name: &str, step: usize) -> String {
    match language {
        Language::En => format!("{name} failed at step {step}"),
        Language::Es => format!("{name} falló en el paso {step}"),
    }
}

/// Announces that a job's run was stopped.
///
/// # Arguments
/// * `language` - The display language.
/// * `name` - The job's name.
///
/// # Returns
/// Text such as `Deploy stopped` or `Deploy se detuvo`.
pub fn job_stopped(language: Language, name: &str) -> String {
    match language {
        Language::En => format!("{name} stopped"),
        Language::Es => format!("{name} se detuvo"),
    }
}

/// Announces that a job's run could not start a step.
///
/// # Arguments
/// * `language` - The display language.
/// * `name` - The job's name.
///
/// # Returns
/// Text such as `Deploy couldn't start` or `Deploy no pudo empezar`.
pub fn job_not_started(language: Language, name: &str) -> String {
    match language {
        Language::En => format!("{name} couldn't start"),
        Language::Es => format!("{name} no pudo empezar"),
    }
}

/// Explains what quitting does to running jobs.
///
/// # Arguments
/// * `language` - The display language.
/// * `count` - How many jobs are running.
///
/// # Returns
/// Text such as `2 jobs are running. Rustle stops them before quitting.`.
pub fn running_jobs(language: Language, count: usize) -> String {
    match (language, count) {
        (Language::En, 1) => "1 job is running. Rustle stops it before quitting.".to_string(),
        (Language::En, _) => {
            format!("{count} jobs are running. Rustle stops them before quitting.")
        }
        (Language::Es, 1) => "Hay 1 tarea en marcha. Rustle la detiene antes de salir.".to_string(),
        (Language::Es, _) => {
            format!("Hay {count} tareas en marcha. Rustle las detiene antes de salir.")
        }
    }
}

/// Says that a job is still running.
///
/// # Arguments
/// * `language` - The display language.
/// * `name` - The job's name.
///
/// # Returns
/// Text such as `Deploy is still running.` or `Deploy sigue en marcha.`.
pub fn still_running(language: Language, name: &str) -> String {
    match language {
        Language::En => format!("{name} is still running."),
        Language::Es => format!("{name} sigue en marcha."),
    }
}

/// Titles the dialog that asks for a run's values.
///
/// # Arguments
/// * `language` - The display language.
/// * `name` - The job's name.
///
/// # Returns
/// Text such as `Run Deploy` or `Ejecutar Deploy`.
pub fn play_title(language: Language, name: &str) -> String {
    match language {
        Language::En => format!("Run {name}"),
        Language::Es => format!("Ejecutar {name}"),
    }
}

/// Shows a duration as a clock.
///
/// # Arguments
/// * `millis` - The duration in milliseconds.
///
/// # Returns
/// Text such as `00:34` or `1:02:03`.
pub fn clock(millis: u128) -> String {
    let seconds = millis / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// Describes how much of the storage limit is in use.
///
/// # Arguments
/// * `language` - The display language.
/// * `used` - Bytes in use.
/// * `limit` - The limit in bytes.
///
/// # Returns
/// Text such as `12 MB of 512 MB`.
pub fn storage(language: Language, used: u64, limit: u64) -> String {
    let (used, limit) = (size(language, used), size(language, limit));
    match language {
        Language::En => format!("{used} of {limit}"),
        Language::Es => format!("{used} de {limit}"),
    }
}

/// Reports a finished deletion.
///
/// # Arguments
/// * `language` - The display language.
/// * `sessions` - How many sessions were deleted.
/// * `bytes` - The space freed.
///
/// # Returns
/// Text such as `Deleted 3 sessions, 4.5 MB freed`.
pub fn deleted(language: Language, sessions: usize, bytes: u64) -> String {
    let freed = size(language, bytes);
    match (language, sessions) {
        (Language::En, 1) => format!("Deleted 1 session, {freed} freed"),
        (Language::En, _) => format!("Deleted {sessions} sessions, {freed} freed"),
        (Language::Es, 1) => format!("Se borró 1 sesión y se liberaron {freed}"),
        (Language::Es, _) => format!("Se borraron {sessions} sesiones y se liberaron {freed}"),
    }
}

/// Explains what deleting all history removes.
///
/// # Arguments
/// * `language` - The display language.
/// * `sessions` - How many closed sessions there are.
/// * `bytes` - Their size.
///
/// # Returns
/// The confirmation text.
pub fn delete_all_body(language: Language, sessions: usize, bytes: u64) -> String {
    let total = size(language, bytes);
    match language {
        Language::En => format!(
            "Rustle removes the commands and output of {} ({total}) from this Mac. Open sessions stay. macOS may keep local Time Machine snapshots for up to about 24 hours.",
            if sessions == 1 {
                "1 closed session".to_string()
            } else {
                format!("{sessions} closed sessions")
            }
        ),
        Language::Es => format!(
            "Rustle borra de este Mac los comandos y la salida de {} ({total}). Las sesiones abiertas se mantienen. macOS puede conservar instantáneas locales de Time Machine hasta unas 24 horas.",
            if sessions == 1 {
                "1 sesión cerrada".to_string()
            } else {
                format!("{sessions} sesiones cerradas")
            }
        ),
    }
}

/// Explains what clearing a job's run history removes.
///
/// # Arguments
/// * `language` - The display language.
/// * `runs` - How many finished runs there are.
/// * `bytes` - Their size.
/// * `running` - True when a run of the job is in progress.
///
/// # Returns
/// The confirmation text.
pub fn clear_runs_body(language: Language, runs: usize, bytes: u64, running: bool) -> String {
    let total = size(language, bytes);
    let body = match (language, runs) {
        (Language::En, 1) => {
            format!("Rustle removes 1 run and its output ({total}) from this Mac.")
        }
        (Language::En, _) => {
            format!("Rustle removes {runs} runs and their output ({total}) from this Mac.")
        }
        (Language::Es, 1) => format!("Rustle borra de este Mac 1 ejecución y su salida ({total})."),
        (Language::Es, _) => {
            format!("Rustle borra de este Mac {runs} ejecuciones y su salida ({total}).")
        }
    };
    if !running {
        return body;
    }
    match language {
        Language::En => format!("{body} The run in progress stays."),
        Language::Es => format!("{body} La ejecución en marcha se mantiene."),
    }
}

/// Names a log entry for scheduled runs that did not happen.
///
/// # Arguments
/// * `language` - The display language.
/// * `count` - How many fires were skipped.
///
/// # Returns
/// Text such as `Skipped` or `Skipped ×3`.
pub fn skipped_times(language: Language, count: u32) -> String {
    let word = match language {
        Language::En => "Skipped",
        Language::Es => "Omitida",
    };
    match count {
        0 | 1 => word.to_string(),
        _ => format!("{word} ×{count}"),
    }
}

/// Explains a character an alias name cannot hold.
///
/// # Arguments
/// * `language` - The display language.
/// * `character` - The character.
///
/// # Returns
/// The message, with the allowed characters.
pub fn alias_bad_character(language: Language, character: char) -> String {
    if character.is_whitespace() {
        return match language {
            Language::En => {
                "A name can't have spaces; use letters, digits and _ - . + : @ , %".to_string()
            }
            Language::Es => {
                "Un nombre no puede tener espacios; usa letras, números y _ - . + : @ , %"
                    .to_string()
            }
        };
    }
    match language {
        Language::En => {
            format!("“{character}” can't be in a name; use letters, digits and _ - . + : @ , %")
        }
        Language::Es => {
            format!("“{character}” no puede ir en un nombre; usa letras, números y _ - . + : @ , %")
        }
    }
}

/// Explains a character an alias name cannot start with.
///
/// # Arguments
/// * `language` - The display language.
/// * `character` - The first character.
///
/// # Returns
/// The message.
pub fn alias_bad_start(language: Language, character: char) -> String {
    match language {
        Language::En => format!("A name can't start with “{character}”"),
        Language::Es => format!("Un nombre no puede empezar por “{character}”"),
    }
}

/// Warns that an alias hides a command of the same name.
///
/// # Arguments
/// * `language` - The display language.
/// * `name` - The command.
///
/// # Returns
/// The hint.
pub fn alias_hides_command(language: Language, name: &str) -> String {
    match language {
        Language::En => format!("Hides the command “{name}” in your shell"),
        Language::Es => format!("Oculta el comando “{name}” de tu shell"),
    }
}

/// Warns that an alias replaces one the shell already defines.
///
/// # Arguments
/// * `language` - The display language.
/// * `name` - The shell's alias.
///
/// # Returns
/// The hint.
pub fn alias_replaces_shell_alias(language: Language, name: &str) -> String {
    match language {
        Language::En => format!("Replaces your shell's alias “{name}”"),
        Language::Es => format!("Reemplaza el alias “{name}” de tu shell"),
    }
}

/// Reports a startup file the purge took Rustle's line out of.
///
/// # Arguments
/// * `language` - The display language.
/// * `path` - The startup file.
///
/// # Returns
/// The line.
pub fn rc_line_removed(language: Language, path: &str) -> String {
    match language {
        Language::En => format!("Removed Rustle's line from {path}"),
        Language::Es => format!("Se quitó la línea de Rustle de {path}"),
    }
}

/// Reports a startup file whose own line the purge left alone.
///
/// # Arguments
/// * `language` - The display language.
/// * `path` - The startup file.
///
/// # Returns
/// The line.
pub fn rc_line_kept(language: Language, path: &str) -> String {
    match language {
        Language::En => format!("Left your own line in {path}"),
        Language::Es => format!("Se dejó tu propia línea en {path}"),
    }
}

/// Reports a startup file the purge could not edit.
///
/// # Arguments
/// * `language` - The display language.
/// * `path` - The startup file.
/// * `reason` - The system's error.
///
/// # Returns
/// The line.
pub fn rc_line_not_removed(language: Language, path: &str, reason: &str) -> String {
    match language {
        Language::En => format!("Couldn't remove Rustle's line from {path}: {reason}"),
        Language::Es => format!("No se pudo quitar la línea de Rustle de {path}: {reason}"),
    }
}

/// Reports a path the purge removed.
///
/// # Arguments
/// * `language` - The display language.
/// * `path` - The path.
/// * `bytes` - Its size.
///
/// # Returns
/// Text such as `Removed /x (2 KB)`.
pub fn removed(language: Language, path: &str, bytes: u64) -> String {
    let freed = size(language, bytes);
    match language {
        Language::En => format!("Removed {path} ({freed})"),
        Language::Es => format!("Borrado {path} ({freed})"),
    }
}

/// Reports a path the purge could not remove.
///
/// # Arguments
/// * `language` - The display language.
/// * `path` - The path.
/// * `reason` - The system's error.
///
/// # Returns
/// Text such as `Could not remove /x: Permission denied`.
pub fn not_removed(language: Language, path: &str, reason: &str) -> String {
    match language {
        Language::En => format!("Could not remove {path}: {reason}"),
        Language::Es => format!("No se pudo borrar {path}: {reason}"),
    }
}

/// Reports the total space a purge freed.
///
/// # Arguments
/// * `language` - The display language.
/// * `bytes` - The space freed.
///
/// # Returns
/// Text such as `Freed 3 MB`.
pub fn freed(language: Language, bytes: u64) -> String {
    let total = size(language, bytes);
    match language {
        Language::En => format!("Freed {total}"),
        Language::Es => format!("Se liberaron {total}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_history_texts_count_runs_and_skips() {
        assert_eq!(
            clear_runs_body(Language::En, 1, 1536, false),
            "Rustle removes 1 run and its output (1.5 KB) from this Mac."
        );
        assert_eq!(
            clear_runs_body(Language::Es, 4, 1536, true),
            "Rustle borra de este Mac 4 ejecuciones y su salida (1,5 KB). La ejecución en marcha se mantiene."
        );
        assert_eq!(skipped_times(Language::En, 1), "Skipped");
        assert_eq!(skipped_times(Language::Es, 3), "Omitida ×3");
    }

    #[test]
    fn sizes_use_the_language_decimal_separator() {
        assert_eq!(size(Language::En, 0), "0 B");
        assert_eq!(size(Language::En, 1023), "1023 B");
        assert_eq!(size(Language::En, 1024), "1 KB");
        assert_eq!(size(Language::En, 1536), "1.5 KB");
        assert_eq!(size(Language::Es, 1536), "1,5 KB");
        assert_eq!(size(Language::En, 512 * 1024 * 1024), "512 MB");
        assert_eq!(size(Language::En, 150 * 1024 + 300), "150 KB");
        assert_eq!(size(Language::En, 1024 * 1024 - 1), "1 MB");
        assert_eq!(size(Language::En, 3 * 1024_u64.pow(4)), "3 TB");
        assert_eq!(size(Language::En, 5000 * 1024_u64.pow(4)), "5000 TB");
    }

    #[test]
    fn ages_round_down_to_the_largest_unit() {
        let now = 10 * DAY_MS;
        assert_eq!(ago(Language::En, now, now), "just now");
        assert_eq!(ago(Language::Es, now, now + 5_000), "ahora");
        assert_eq!(ago(Language::En, now, now - 5 * MINUTE_MS - 1), "5 min ago");
        assert_eq!(ago(Language::Es, now, now - 3 * HOUR_MS), "hace 3 h");
        assert_eq!(ago(Language::En, now, now - 2 * DAY_MS), "2 d ago");
    }

    #[test]
    fn counts_and_reports_agree_in_number() {
        assert_eq!(commands(Language::En, 1), "1 command");
        assert_eq!(commands(Language::Es, 0), "0 comandos");
        assert_eq!(
            storage(Language::Es, 1536 * 1024, 512 * 1024 * 1024),
            "1,5 MB de 512 MB"
        );
        assert_eq!(
            deleted(Language::En, 1, 2048),
            "Deleted 1 session, 2 KB freed"
        );
        assert_eq!(
            deleted(Language::Es, 3, 0),
            "Se borraron 3 sesiones y se liberaron 0 B"
        );
        assert!(delete_all_body(Language::En, 1, 10).contains("1 closed session (10 B)"));
        assert!(delete_all_body(Language::Es, 4, 10).contains("4 sesiones cerradas"));
    }

    #[test]
    fn purge_lines_name_the_path_and_the_size() {
        assert_eq!(removed(Language::En, "/a", 2048), "Removed /a (2 KB)");
        assert_eq!(
            not_removed(Language::Es, "/b", "denied"),
            "No se pudo borrar /b: denied"
        );
        assert_eq!(freed(Language::Es, 1536), "Se liberaron 1,5 KB");
    }

    #[test]
    fn alias_messages_name_the_character_or_the_spaces() {
        assert!(alias_bad_character(Language::En, '/').starts_with("“/”"));
        assert!(alias_bad_character(Language::En, ' ').contains("spaces"));
        assert!(alias_bad_character(Language::Es, '\t').contains("espacios"));
        assert_eq!(
            alias_bad_start(Language::En, '-'),
            "A name can't start with “-”"
        );
        assert!(alias_hides_command(Language::Es, "ls").contains("“ls”"));
        assert!(alias_replaces_shell_alias(Language::En, "ll").contains("“ll”"));
    }

    #[test]
    fn run_texts_count_steps_from_one_and_read_as_clocks() {
        assert_eq!(step_progress(Language::En, 2, 5), "Step 2/5");
        assert_eq!(paused_at(Language::Es, 1, 3), "En pausa · paso 1/3");
        assert_eq!(retrying_in(Language::En, 0), "Retrying in 1 s");
        assert_eq!(failed_at(Language::Es, 3), "Falló en el paso 3");
        assert_eq!(
            job_failed_at(Language::En, "Deploy", 2),
            "Deploy failed at step 2"
        );
        assert_eq!(job_stopped(Language::Es, "Backup"), "Backup se detuvo");
        assert!(running_jobs(Language::En, 1).starts_with("1 job is"));
        assert!(running_jobs(Language::Es, 3).contains("3 tareas"));
        assert_eq!(clock(0), "00:00");
        assert_eq!(clock(34_999), "00:34");
        assert_eq!(clock(3_723_000), "1:02:03");
    }
}
