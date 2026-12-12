#![allow(dead_code)]

use rustle_jobs::{EnvVar, Job, JobUid, Mode, Schedule, Step, Variable};

/// Builds a job with one step per command and nothing else set.
///
/// # Arguments
/// * `commands` - The step commands.
///
/// # Returns
/// The job.
pub fn job(commands: &[&str]) -> Job {
    Job {
        uid: JobUid::from_bytes([7; 16]),
        name: "Deploy".to_string(),
        description: String::new(),
        steps: commands.iter().map(|command| Step::new(command)).collect(),
        variables: Vec::new(),
        env: Vec::new(),
        cwd: String::new(),
        mode: Mode::Visible,
        schedule: Schedule::Off,
        created_ms: 0,
        updated_ms: 0,
    }
}

/// Builds an environment variable.
///
/// # Arguments
/// * `name` - Its name.
/// * `value` - Its value.
///
/// # Returns
/// The variable.
pub fn env(name: &str, value: &str) -> EnvVar {
    EnvVar {
        name: name.to_string(),
        value: value.to_string(),
    }
}

/// Builds the settings of a secret variable.
///
/// # Arguments
/// * `name` - Its name.
///
/// # Returns
/// The variable.
pub fn secret(name: &str) -> Variable {
    Variable {
        secret: true,
        ..Variable::named(name)
    }
}

/// Builds the settings of a variable with a default.
///
/// # Arguments
/// * `name` - Its name.
/// * `default` - Its default value.
///
/// # Returns
/// The variable.
pub fn with_default(name: &str, default: &str) -> Variable {
    Variable {
        default: Some(default.to_string()),
        ..Variable::named(name)
    }
}

/// Turns name and value pairs into owned strings.
///
/// # Arguments
/// * `pairs` - The pairs.
///
/// # Returns
/// The owned pairs.
pub fn values(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}
