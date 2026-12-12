#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use rustle_core::i18n::Language;
use rustle_jobs::{
    CronError, CronField, Every, Field, Job, MAX_COMMAND_BYTES, MAX_CWD_BYTES,
    MAX_DESCRIPTION_CHARS, MAX_ENV, MAX_NAME_CHARS, MAX_STEPS, MAX_VALUE_BYTES, Policy, Problem,
    Schedule, ScheduleError, Step, Unit, ValueProblem, Variable, is_name, list_order,
};
use support::{env, job, secret, with_default};

fn every(amount: u32, unit: Unit) -> Schedule {
    Schedule::Every(Every {
        amount,
        unit,
        anchor_ms: 0,
    })
}

#[test]
fn a_plain_job_has_no_problems() {
    let mut job = job(&["make build", "make test"]);
    job.description = "Builds and tests".to_string();
    job.cwd = "~/code/app".to_string();
    job.env = vec![env("RUST_LOG", "debug")];
    job.schedule = every(15, Unit::Minutes);
    assert_eq!(job.problems(), Vec::<Problem>::new());
}

#[test]
fn the_name_must_be_one_short_line() {
    let mut job = job(&["true"]);
    for (name, problem) in [
        ("", Some(Problem::NameEmpty)),
        ("   ", Some(Problem::NameEmpty)),
        ("a\nb", Some(Problem::NameMultiline)),
        ("a\rb", Some(Problem::NameMultiline)),
        (&"é".repeat(MAX_NAME_CHARS), None),
        (&"é".repeat(MAX_NAME_CHARS + 1), Some(Problem::NameTooLong)),
    ] {
        job.name = name.to_string();
        assert_eq!(job.problems().first(), problem.as_ref(), "{name:?}");
    }
    assert_eq!(Problem::NameEmpty.field(), Field::Name);
}

#[test]
fn the_description_is_optional_and_one_short_line() {
    let mut job = job(&["true"]);
    job.description = "x".repeat(MAX_DESCRIPTION_CHARS);
    assert!(job.problems().is_empty());
    job.description.push('x');
    assert_eq!(job.problems(), vec![Problem::DescriptionTooLong]);
    job.description = "two\nlines".to_string();
    assert_eq!(job.problems(), vec![Problem::DescriptionMultiline]);
    assert_eq!(Problem::DescriptionTooLong.field(), Field::Description);
}

#[test]
fn steps_are_counted_and_each_command_is_checked() {
    assert_eq!(job(&[]).problems(), vec![Problem::NoSteps]);
    let many: Vec<&str> = vec!["true"; MAX_STEPS + 1];
    assert_eq!(job(&many).problems(), vec![Problem::TooManySteps]);
    assert!(job(&vec!["true"; MAX_STEPS]).problems().is_empty());
    let long = "x".repeat(MAX_COMMAND_BYTES + 1);
    let job = job(&[" ", "a\nb", &long, &"x".repeat(MAX_COMMAND_BYTES), "a\0b"]);
    assert_eq!(
        job.problems(),
        vec![
            Problem::CommandEmpty(0),
            Problem::CommandMultiline(1),
            Problem::CommandTooLong(2),
            Problem::CommandMultiline(4),
        ]
    );
    assert_eq!(Problem::CommandTooLong(2).field(), Field::Step(2));
    assert_eq!(Problem::NoSteps.field(), Field::Steps);
}

#[test]
fn retries_go_from_one_to_ten() {
    let mut job = job(&["a", "b", "c", "d"]);
    job.steps[0].policy = Policy::Retry(0);
    job.steps[1].policy = Policy::Retry(1);
    job.steps[2].policy = Policy::Retry(10);
    job.steps[3].policy = Policy::Retry(11);
    assert_eq!(
        job.problems(),
        vec![Problem::RetriesOutOfRange(0), Problem::RetriesOutOfRange(3)]
    );
}

#[test]
fn variables_are_derived_from_steps_env_and_folder_in_first_appearance_order() {
    let mut job = job(&["deploy {{target}} --tag {{tag}}", "echo {{target}}"]);
    job.env = vec![env("TOKEN", "{{token}}"), env("MODE", "{{ mode }}")];
    job.cwd = "~/{{project}}".to_string();
    assert_eq!(
        job.variable_names(),
        vec!["target", "tag", "token", "project"]
    );
    job.variables = vec![
        with_default("tag", "latest"),
        with_default("gone", "x"),
        Variable {
            default: Some("hidden".to_string()),
            last: Some("old".to_string()),
            ..secret("token")
        },
    ];
    let variables = job.variables();
    assert_eq!(
        variables,
        vec![
            Variable::named("target"),
            with_default("tag", "latest"),
            secret("token"),
            Variable::named("project"),
        ]
    );
    job.normalize_variables();
    assert_eq!(job.variables, variables);
    job.steps[0].command = "deploy {{target}}".to_string();
    job.normalize_variables();
    job.steps[0].command = "deploy {{target}} --tag {{tag}}".to_string();
    assert_eq!(job.variables()[1], Variable::named("tag"));
}

#[test]
fn defaults_are_checked_but_may_be_empty() {
    let mut job = job(&["echo {{a}} {{b}} {{c}}"]);
    job.variables = vec![
        with_default("a", ""),
        with_default("b", &"x".repeat(MAX_VALUE_BYTES + 1)),
        with_default("c", "one\ntwo"),
    ];
    assert_eq!(
        job.problems(),
        vec![Problem::DefaultTooLong(1), Problem::DefaultMultiline(2)]
    );
    assert_eq!(Problem::DefaultTooLong(1).field(), Field::Variable(1));
}

#[test]
fn a_secret_inside_single_quotes_is_a_problem_of_its_step() {
    let mut job = job(&[
        "curl -H 'Authorization: {{token}}'",
        "curl -H \"Authorization: {{token}}\"",
        "echo '{{name}}'",
        "echo $'{{token}}'",
    ]);
    job.variables = vec![secret("token")];
    assert_eq!(
        job.problems(),
        vec![
            Problem::SecretInSingleQuotes(0),
            Problem::SecretInSingleQuotes(3)
        ]
    );
}

#[test]
fn environment_names_follow_the_shell_rule_and_skip_what_rustle_sets() {
    let mut job = job(&["true"]);
    job.env = vec![
        env("", "x"),
        env("1A", "x"),
        env("A-B", "x"),
        env("RUSTLE_JOB", "x"),
        env("PWD", "x"),
        env("GOOD", "x"),
        env("GOOD", "y"),
        env("_ok9", &"v".repeat(MAX_VALUE_BYTES + 1)),
        env("LINES", "a\nb"),
        env("EMPTY", ""),
    ];
    assert_eq!(
        job.problems(),
        vec![
            Problem::EnvNameEmpty(0),
            Problem::EnvNameInvalid(1),
            Problem::EnvNameInvalid(2),
            Problem::EnvNameReserved(3),
            Problem::EnvNameReserved(4),
            Problem::EnvNameDuplicate(6),
            Problem::EnvValueTooLong(7),
            Problem::EnvValueMultiline(8),
        ]
    );
    assert_eq!(Problem::EnvNameEmpty(0).field(), Field::EnvName(0));
    assert_eq!(Problem::EnvValueTooLong(7).field(), Field::EnvValue(7));
    job.env = (0..=MAX_ENV)
        .map(|index| env(&format!("V{index}"), "x"))
        .collect();
    assert_eq!(job.problems(), vec![Problem::TooManyEnv]);
    assert_eq!(Problem::TooManyEnv.field(), Field::Environment);
}

#[test]
fn the_folder_is_absolute_one_line_and_free_of_secrets() {
    let mut job = job(&["echo {{token}}"]);
    job.variables = vec![secret("token")];
    for (cwd, problems) in [
        ("", vec![]),
        ("~", vec![]),
        ("~/code", vec![]),
        ("/tmp", vec![]),
        ("{{root}}/app", vec![]),
        ("code", vec![Problem::CwdRelative]),
        ("~user/code", vec![Problem::CwdRelative]),
        ("/a\nb", vec![Problem::CwdMultiline]),
        ("/{{token}}", vec![Problem::SecretInCwd]),
    ] {
        job.cwd = cwd.to_string();
        assert_eq!(job.problems(), problems, "{cwd:?}");
    }
    job.cwd = format!("/{}", "a".repeat(MAX_CWD_BYTES));
    assert_eq!(job.problems(), vec![Problem::CwdTooLong]);
    assert_eq!(Problem::SecretInCwd.field(), Field::Cwd);
}

#[test]
fn a_schedule_needs_a_valid_timing_defaults_and_no_secret() {
    let mut job = job(&["deploy {{target}} {{token}} {{tag}}"]);
    job.variables = vec![secret("token"), with_default("tag", "latest")];
    job.schedule = every(0, Unit::Minutes);
    assert_eq!(
        job.problems(),
        vec![
            Problem::Schedule(ScheduleError::Interval),
            Problem::ScheduleWithSecret,
            Problem::ScheduleNeedsDefault(0),
        ]
    );
    job.schedule = Schedule::Cron("0 0 31 2 *".to_string());
    assert_eq!(
        job.problems()[0],
        Problem::Schedule(ScheduleError::Cron(CronError::NeverFires))
    );
    assert_eq!(Problem::ScheduleWithSecret.field(), Field::Schedule);
    assert_eq!(Problem::ScheduleNeedsDefault(0).field(), Field::Variable(0));
    job.schedule = Schedule::Off;
    assert!(job.problems().is_empty());
}

#[test]
fn intervals_go_from_one_minute_to_a_year() {
    for (amount, unit, ok) in [
        (1, Unit::Minutes, true),
        (525_600, Unit::Minutes, true),
        (525_601, Unit::Minutes, false),
        (8760, Unit::Hours, true),
        (8761, Unit::Hours, false),
        (365, Unit::Days, true),
        (366, Unit::Days, false),
        (0, Unit::Days, false),
        (u32::MAX, Unit::Days, false),
    ] {
        assert_eq!(
            every(amount, unit).timing().is_ok(),
            ok,
            "{amount} {unit:?}"
        );
    }
}

#[test]
fn names_follow_the_identifier_rule() {
    for good in ["a", "_", "A_1", "tag", &"a".repeat(64)] {
        assert!(is_name(good), "{good}");
    }
    for bad in ["", "1a", "a-b", "a b", "é", &"a".repeat(65)] {
        assert!(!is_name(bad), "{bad}");
    }
}

#[test]
fn the_list_sorts_by_name_ignoring_case_then_by_creation() {
    let named = |name: &str, created_ms: i64| Job {
        name: name.to_string(),
        created_ms,
        ..job(&["true"])
    };
    let mut jobs = [named("beta", 1), named("Alpha", 5), named("alpha", 2)];
    jobs.sort_by(list_order);
    let order: Vec<(&str, i64)> = jobs
        .iter()
        .map(|job| (job.name.as_str(), job.created_ms))
        .collect();
    assert_eq!(order, vec![("alpha", 2), ("Alpha", 5), ("beta", 1)]);
}

#[test]
fn every_problem_has_a_message_in_both_languages() {
    let problems = vec![
        Problem::NameEmpty,
        Problem::NameTooLong,
        Problem::NameMultiline,
        Problem::DescriptionTooLong,
        Problem::DescriptionMultiline,
        Problem::NoSteps,
        Problem::TooManySteps,
        Problem::CommandEmpty(0),
        Problem::CommandTooLong(0),
        Problem::CommandMultiline(0),
        Problem::RetriesOutOfRange(0),
        Problem::SecretInSingleQuotes(0),
        Problem::DefaultTooLong(0),
        Problem::DefaultMultiline(0),
        Problem::TooManyEnv,
        Problem::EnvNameEmpty(0),
        Problem::EnvNameInvalid(0),
        Problem::EnvNameReserved(0),
        Problem::EnvNameDuplicate(0),
        Problem::EnvValueTooLong(0),
        Problem::EnvValueMultiline(0),
        Problem::CwdTooLong,
        Problem::CwdMultiline,
        Problem::CwdRelative,
        Problem::SecretInCwd,
        Problem::Schedule(ScheduleError::Interval),
        Problem::ScheduleNeedsDefault(0),
        Problem::ScheduleWithSecret,
    ];
    let cron_errors = vec![
        CronError::Empty,
        CronError::FieldCount(3),
        CronError::SecondsField,
        CronError::Reboot,
        CronError::UnknownMacro("@often".to_string()),
        CronError::Last,
        CronError::NearestWeekday,
        CronError::NthWeekday,
        CronError::AnyValue,
        CronError::BadValue {
            field: CronField::Month,
            text: "x".to_string(),
        },
        CronError::OutOfRange {
            field: CronField::Hour,
            value: 24,
        },
        CronError::BadRange {
            field: CronField::DayOfWeek,
            text: "5-1".to_string(),
        },
        CronError::ZeroStep(CronField::Minute),
        CronError::NeverFires,
    ];
    let messages = problems
        .iter()
        .map(|problem| (problem.message(Language::En), problem.message(Language::Es)))
        .chain(cron_errors.iter().map(|error| {
            (
                Problem::Schedule(ScheduleError::Cron(error.clone())).message(Language::En),
                error.message(Language::Es),
            )
        }))
        .chain(
            [
                ValueProblem::Empty,
                ValueProblem::TooLong,
                ValueProblem::Multiline,
            ]
            .into_iter()
            .map(|problem| (problem.message(Language::En), problem.message(Language::Es))),
        );
    for (en, es) in messages {
        assert!(!en.is_empty() && !es.is_empty());
        assert_ne!(en, es);
    }
    assert_eq!(
        Problem::CommandMultiline(0).message(Language::En),
        "One line: join commands with && or add a step"
    );
}

#[test]
fn a_step_is_created_with_the_stop_policy() {
    assert_eq!(
        Step::new("ls"),
        Step {
            command: "ls".to_string(),
            policy: Policy::Stop
        }
    );
}
