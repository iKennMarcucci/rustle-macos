#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use rustle_jobs::{
    Binding, MASK, MAX_VALUE_BYTES, Missing, Policy, ResolveError, ResolvedStep, ValueProblem,
    mask_secrets, placeholders, render_command, render_value, resolve, secret_env,
    single_quoted_placeholders, value_problem,
};
use support::{env, job, secret, values};

fn bind(name: &str, value: &str, secret: bool) -> Binding {
    Binding {
        name: name.to_string(),
        value: value.to_string(),
        secret,
    }
}

#[test]
fn only_exact_placeholders_are_variables() {
    assert_eq!(
        placeholders("deploy {{env}} {{tag}} {{env}}"),
        vec!["env", "tag", "env"]
    );
    for literal in [
        "{{ name }}",
        "{{.State.Status}}",
        "${{ github.sha }}",
        "{{a-b}}",
        "{{1a}}",
        "{{}}",
        "{{name}",
        "{name}}",
        "{{name }}",
        "plain text",
    ] {
        assert!(placeholders(literal).is_empty(), "{literal}");
    }
    assert_eq!(placeholders("{{{x}}}"), vec!["x"]);
    assert_eq!(placeholders("a{{b}}c{{d}}"), vec!["b", "d"]);
    assert_eq!(
        placeholders(&format!("{{{{{}}}}}", "a".repeat(65))),
        Vec::<&str>::new()
    );
}

#[test]
fn a_backslash_keeps_a_placeholder_literal() {
    assert!(placeholders(r"echo \{{name}}").is_empty());
    let bindings = [bind("name", "value", false)];
    assert_eq!(
        render_command(r"echo \{{name}} {{name}}", &bindings).unwrap(),
        "echo {{name}} value"
    );
    assert_eq!(
        render_command(r"a\b {{name}}", &bindings).unwrap(),
        r"a\b value"
    );
}

#[test]
fn values_go_in_as_text_and_secrets_as_an_environment_reference() {
    let bindings = [
        bind("flags", "-v --dry-run", false),
        bind("token", "s3cr3t!", true),
    ];
    assert_eq!(
        render_command("tool {{flags}} --token \"{{token}}\"", &bindings).unwrap(),
        "tool -v --dry-run --token \"${RUSTLE_SECRET_token}\""
    );
    assert_eq!(
        render_value("Bearer {{token}}", &bindings).unwrap(),
        "Bearer s3cr3t!"
    );
    assert_eq!(secret_env("token"), "RUSTLE_SECRET_token");
    assert_eq!(
        render_command("no placeholders", &[]).unwrap(),
        "no placeholders"
    );
}

#[test]
fn an_empty_or_missing_value_is_never_substituted() {
    let bindings = [bind("dir", "", false)];
    assert_eq!(
        render_command("rm -rf {{dir}}/", &bindings),
        Err(Missing("dir".to_string()))
    );
    assert_eq!(
        render_value("{{other}}", &bindings),
        Err(Missing("other".to_string()))
    );
}

#[test]
fn values_are_one_line_up_to_the_limit() {
    assert_eq!(value_problem(""), Some(ValueProblem::Empty));
    assert_eq!(value_problem("a\nb"), Some(ValueProblem::Multiline));
    assert_eq!(value_problem("a\0b"), Some(ValueProblem::Multiline));
    assert_eq!(value_problem(&"x".repeat(MAX_VALUE_BYTES)), None);
    assert_eq!(
        value_problem(&"x".repeat(MAX_VALUE_BYTES + 1)),
        Some(ValueProblem::TooLong)
    );
    assert_eq!(value_problem(" "), None);
}

#[test]
fn the_quote_scanner_finds_placeholders_a_shell_would_not_expand() {
    let cases: [(&str, Vec<&str>); 9] = [
        ("echo '{{a}}' \"{{b}}\" {{c}}", vec!["a"]),
        ("echo \"it's {{a}}\"", vec![]),
        ("echo it\\'s {{a}}", vec![]),
        ("echo $'x {{a}}' {{b}}", vec!["a"]),
        ("echo $'it\\'s {{a}}'", vec!["a"]),
        ("echo 'a' {{b}} 'c {{d}}'", vec!["d"]),
        ("echo \"$'{{a}}'\"", vec![]),
        ("echo '\\' {{a}}", vec![]),
        ("echo \\{{a}} '{{b}}'", vec!["b"]),
    ];
    for (command, expected) in cases {
        assert_eq!(single_quoted_placeholders(command), expected, "{command}");
    }
}

#[test]
fn resolve_fills_steps_env_and_folder() {
    let mut job = job(&["deploy {{target}} --token \"{{token}}\"", "echo done"]);
    job.steps[1].policy = Policy::Continue;
    job.env = vec![env("AUTH", "Bearer {{token}}"), env("TARGET", "{{target}}")];
    job.cwd = "~/apps/{{target}}".to_string();
    job.variables = vec![secret("token")];
    let resolved = resolve(
        &job,
        &values(&[("target", "prod"), ("token", "hunter22"), ("unused", "x")]),
        "/Users/me",
    )
    .unwrap();
    assert_eq!(
        resolved.steps,
        vec![
            ResolvedStep {
                command: "deploy prod --token \"${RUSTLE_SECRET_token}\"".to_string(),
                policy: Policy::Stop,
            },
            ResolvedStep {
                command: "echo done".to_string(),
                policy: Policy::Continue,
            },
        ]
    );
    assert_eq!(
        resolved.env,
        values(&[
            ("AUTH", "Bearer hunter22"),
            ("TARGET", "prod"),
            ("RUSTLE_SECRET_token", "hunter22"),
        ])
    );
    assert_eq!(resolved.cwd, "/Users/me/apps/prod");
    assert_eq!(resolved.secrets, vec!["hunter22".to_string()]);
    assert!(
        resolved
            .steps
            .iter()
            .all(|step| !step.command.contains("hunter22"))
    );
}

#[test]
fn a_secret_only_used_in_the_environment_is_not_exported_again() {
    let mut job = job(&["./deploy"]);
    job.env = vec![env("API_TOKEN", "{{token}}")];
    job.variables = vec![secret("token")];
    let resolved = resolve(&job, &values(&[("token", "abcd")]), "/h").unwrap();
    assert_eq!(resolved.env, values(&[("API_TOKEN", "abcd")]));
    assert_eq!(resolved.secrets, vec!["abcd".to_string()]);
}

#[test]
fn resolve_expands_home_and_refuses_relative_folders() {
    let folder = |cwd: &str, value: &str| {
        let mut job = job(&["true {{x}}"]);
        job.cwd = cwd.to_string();
        resolve(&job, &values(&[("x", value)]), "/Users/me/").map(|resolved| resolved.cwd)
    };
    assert_eq!(folder("", "1"), Ok("/Users/me/".to_string()));
    assert_eq!(folder("~", "1"), Ok("/Users/me/".to_string()));
    assert_eq!(folder("~/a", "1"), Ok("/Users/me/a".to_string()));
    assert_eq!(folder("/srv", "1"), Ok("/srv".to_string()));
    assert_eq!(folder("{{x}}", "/opt/app"), Ok("/opt/app".to_string()));
    assert_eq!(folder("{{x}}", "~/app"), Ok("/Users/me/app".to_string()));
    assert_eq!(
        folder("{{x}}/sub", "rel"),
        Err(vec![ResolveError::CwdRelative("rel/sub".to_string())])
    );
}

#[test]
fn resolve_reports_every_unusable_value() {
    let job = job(&["echo {{a}} {{b}} {{c}} {{d}}"]);
    let errors = resolve(
        &job,
        &values(&[("a", ""), ("b", "x\ny"), ("d", "fine")]),
        "/h",
    )
    .unwrap_err();
    assert_eq!(
        errors,
        vec![
            ResolveError::Value {
                name: "a".to_string(),
                problem: ValueProblem::Empty
            },
            ResolveError::Value {
                name: "b".to_string(),
                problem: ValueProblem::Multiline
            },
            ResolveError::Value {
                name: "c".to_string(),
                problem: ValueProblem::Empty
            },
        ]
    );
}

#[test]
fn secrets_are_masked_in_output_unless_too_short() {
    let secrets = vec![
        "abc".to_string(),
        "hunter22".to_string(),
        "hunter".to_string(),
    ];
    assert_eq!(
        mask_secrets("token=hunter22 short=abc again hunter", &secrets),
        format!("token={MASK} short=abc again {MASK}")
    );
    assert!(matches!(
        mask_secrets("nothing here", &secrets),
        std::borrow::Cow::Borrowed(_)
    ));
    assert_eq!(
        mask_secrets("ñandú ✓", &["ñandú".to_string()]),
        format!("{MASK} ✓")
    );
}
