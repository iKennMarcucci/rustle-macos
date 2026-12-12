#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use support::TRICKY_VALUES;

use rustle_alias::{
    Alias, AliasFile, HEADER, MAX_DESCRIPTION, MAX_NAME, MAX_VALUE, Problem, alias_line,
    name_problem, value_problem,
};

fn alias(name: &str, value: &str, description: Option<&str>) -> Alias {
    Alias::new(name, value, description)
}

fn names(file: &AliasFile) -> Vec<(&str, &str, Option<&str>)> {
    file.aliases()
        .into_iter()
        .map(|alias| {
            (
                alias.name.as_str(),
                alias.value.as_str(),
                alias.description.as_deref(),
            )
        })
        .collect()
}

#[test]
fn names_follow_what_both_shells_accept_at_a_prompt() {
    for good in [
        "gs", "ll", "..", "...", "a.b", "a-b", "a_b", "a+b", "a:b", "a@b", "a,b", "a%b", "A1",
        "_x", "1x",
    ] {
        assert_eq!(name_problem(good), None, "{good}");
    }
    assert_eq!(name_problem(""), Some(Problem::EmptyName));
    assert_eq!(name_problem(&"x".repeat(MAX_NAME)), None);
    assert_eq!(
        name_problem(&"x".repeat(MAX_NAME + 1)),
        Some(Problem::NameTooLong)
    );
    for (bad, c) in [
        ("a b", ' '),
        ("a=b", '='),
        ("a/b", '/'),
        ("a$b", '$'),
        ("a'b", '\''),
        ("a\"b", '"'),
        ("a!b", '!'),
        ("~x", '~'),
        ("a#b", '#'),
        ("a*b", '*'),
        ("a;b", ';'),
        ("é", 'é'),
    ] {
        assert_eq!(name_problem(bad), Some(Problem::BadCharacter(c)), "{bad}");
    }
    for (bad, c) in [("-x", '-'), ("+x", '+'), ("%x", '%')] {
        assert_eq!(name_problem(bad), Some(Problem::BadStart(c)), "{bad}");
    }
    for word in [
        "if",
        "then",
        "fi",
        "for",
        "while",
        "case",
        "function",
        "time",
        "do",
        "done",
        "in",
        "select",
        "coproc",
        "foreach",
        "end",
        "repeat",
        "nocorrect",
        ".",
    ] {
        let problem = name_problem(word);
        assert!(
            matches!(
                problem,
                Some(Problem::ReservedWord | Problem::BadCharacter(_))
            ),
            "{word}: {problem:?}"
        );
    }
    assert_eq!(name_problem("."), Some(Problem::ReservedWord));
    assert_eq!(name_problem("iff"), None);
}

#[test]
fn values_and_descriptions_must_fit_on_one_line() {
    assert_eq!(value_problem("ls"), None);
    assert_eq!(value_problem("  "), Some(Problem::EmptyValue));
    assert_eq!(value_problem("a\nb"), Some(Problem::MultilineValue));
    assert_eq!(value_problem("a\rb"), Some(Problem::MultilineValue));
    assert_eq!(value_problem(&"x".repeat(MAX_VALUE)), None);
    assert_eq!(
        value_problem(&"x".repeat(MAX_VALUE + 1)),
        Some(Problem::ValueTooLong)
    );
    let long = alias("x", "ls", Some(&"d".repeat(MAX_DESCRIPTION + 1)));
    assert_eq!(long.problems(), vec![Problem::DescriptionTooLong]);
    let multi = alias("x", "ls", Some("one\ntwo"));
    assert_eq!(multi.problems(), vec![Problem::MultilineDescription]);
    assert_eq!(alias("x", "ls", Some("   ")).description, None);
    assert_eq!(
        alias("x", "ls", Some("  note ")).description.as_deref(),
        Some("note")
    );
    let all = alias("-x", "", None);
    assert_eq!(
        all.problems(),
        vec![Problem::BadStart('-'), Problem::EmptyValue]
    );
}

#[test]
fn canonical_lines_round_trip_every_tricky_value() {
    for value in TRICKY_VALUES
        .iter()
        .copied()
        .chain([&*"v".repeat(MAX_VALUE)])
    {
        let mut file = AliasFile::default();
        file.upsert(None, alias("t", value, Some("a note # with hash")))
            .unwrap();
        let text = file.serialize();
        assert!(
            text.starts_with(&format!("{HEADER}\n\n# a note # with hash\nalias t='")),
            "{text}"
        );
        let back = AliasFile::parse(&text);
        assert_eq!(
            names(&back),
            vec![("t", value, Some("a note # with hash"))],
            "{value:?}"
        );
        assert_eq!(back.serialize(), text);
    }
    assert_eq!(alias_line("q", "it's"), "alias q='it'\\''s'");
}

#[test]
fn hand_written_forms_are_understood_and_kept_byte_for_byte() {
    let text = "\
# my aliases
alias a='single'
  alias  b=\"double \\\"q\\\" \\\\ \\$HOME \\`x\\` \\n\"
alias c=plain\\ word
alias d=$'it\\'s\\ttab'
alias e='one'\"two\"three
alias f=x=y:z
alias g='trailing'   \t
";
    let file = AliasFile::parse(text);
    assert_eq!(
        names(&file),
        vec![
            ("a", "single", Some("my aliases")),
            ("b", "double \"q\" \\ $HOME `x` \\n", None),
            ("c", "plain word", None),
            ("d", "it's\ttab", None),
            ("e", "onetwothree", None),
            ("f", "x=y:z", None),
            ("g", "trailing", None),
        ]
    );
    assert_eq!(file.serialize(), text);
}

#[test]
fn lines_rustle_cannot_read_literally_stay_raw() {
    let raw = [
        "alias -g G='| grep'",
        "alias -s txt=less",
        "alias x='a' y='b'",
        "alias x='a'; ls",
        "alias x='a' # note",
        "alias x='unclosed",
        "alias x=\"$HOME/bin\"",
        "alias x=\"`date`\"",
        "alias x=~/bin",
        "alias x=*.txt",
        "alias x={a,b}",
        "alias x=$'line\\nbreak'",
        "alias x=",
        "alias x",
        "alias -- x=y",
        "alias !x=y",
        "aliasx=y",
        "export PATH=/bin",
        "ll() { ls -la; }",
        "alias x='a'\r",
    ];
    for line in raw {
        let text = format!("{line}\n");
        let file = AliasFile::parse(&text);
        assert!(
            file.aliases().is_empty(),
            "{line:?} was read as {:?}",
            names(&file)
        );
        assert_eq!(file.serialize(), text, "{line:?}");
    }
}

#[test]
fn descriptions_come_from_the_comment_right_above_and_never_from_the_header() {
    let text = "# header line\n# second header line\n\n# for gs\nalias gs='git status'\n\n# lonely\n\nalias ll='ls -la'\n#\nalias la='ls -A'\n";
    let file = AliasFile::parse(text);
    assert_eq!(
        names(&file),
        vec![
            ("gs", "git status", Some("for gs")),
            ("ll", "ls -la", None),
            ("la", "ls -A", None),
        ]
    );
    assert_eq!(file.serialize(), text);
    let headerless = AliasFile::parse("# about x\nalias x='y'\n");
    assert_eq!(names(&headerless), vec![("x", "y", Some("about x"))]);
}

#[test]
fn a_comment_never_becomes_the_description_of_an_alias_written_below_it() {
    let mut appended = AliasFile::parse("# Rustle aliases.\n");
    appended
        .upsert(None, alias("rok", "echo ok", None))
        .unwrap();
    let text = appended.serialize();
    assert_eq!(text, "# Rustle aliases.\n\nalias rok='echo ok'\n");
    assert_eq!(names(&AliasFile::parse(&text)), [("rok", "echo ok", None)]);

    let mut described = AliasFile::parse("# note\n");
    described
        .upsert(None, alias("a", "b", Some("does a")))
        .unwrap();
    assert_eq!(described.serialize(), "# note\n# does a\nalias a='b'\n");

    let mut edited = AliasFile::parse("# note\n# old\nalias a='b'\n");
    edited.upsert(Some("a"), alias("a", "b", None)).unwrap();
    let text = edited.serialize();
    assert_eq!(text, "# note\n\nalias a='b'\n");
    assert_eq!(names(&AliasFile::parse(&text)), [("a", "b", None)]);

    let mut removed = AliasFile::parse("# note\n# d\nalias a='b'\nalias c='d'\n");
    assert!(removed.remove("a"));
    let text = removed.serialize();
    assert_eq!(text, "# note\n\nalias c='d'\n");
    assert_eq!(names(&AliasFile::parse(&text)), [("c", "d", None)]);

    let mut plain = AliasFile::parse("alias a='b'\nalias c='d'\n");
    assert!(plain.remove("a"));
    assert_eq!(plain.serialize(), "alias c='d'\n");
}

#[test]
fn the_last_definition_wins_and_earlier_ones_stay_raw() {
    let text = "# first\nalias x='one'\nalias y='keep'\n# second\nalias x='two'\n";
    let mut file = AliasFile::parse(text);
    assert_eq!(
        names(&file),
        vec![("y", "keep", None), ("x", "two", Some("second"))]
    );
    assert_eq!(file.serialize(), text);
    assert!(file.remove("x"));
    assert_eq!(file.serialize(), "# first\nalias x='one'\nalias y='keep'\n");
}

#[test]
fn edits_keep_positions_and_untouched_lines() {
    let text = "#!/bin/sh\n\nexport KEEP=1\nalias a=\"first\"\n# about b\nalias b='second'\nalias c='third'\n";
    let mut file = AliasFile::parse(text);
    file.upsert(Some("b"), alias("bee", "second!", Some("renamed")))
        .unwrap();
    file.upsert(None, alias("d", "fourth", None)).unwrap();
    assert!(file.remove("c"));
    assert!(!file.remove("missing"));
    assert_eq!(
        file.serialize(),
        "#!/bin/sh\n\nexport KEEP=1\nalias a=\"first\"\n# renamed\nalias bee='second!'\nalias d='fourth'\n"
    );
    assert_eq!(
        file.upsert(None, alias("a", "dup", None)),
        Err(vec![Problem::Duplicate])
    );
    assert_eq!(
        file.upsert(Some("d"), alias("a", "dup", None)),
        Err(vec![Problem::Duplicate])
    );
    file.upsert(Some("a"), alias("a", "same name", None))
        .unwrap();
    assert_eq!(file.get("a").unwrap().value, "same name");
    file.upsert(Some("gone"), alias("e", "recreated", None))
        .unwrap();
    assert_eq!(file.aliases().last().unwrap().name, "e");
}

#[test]
fn odd_files_parse_without_losing_bytes() {
    let no_newline = "alias a='x'\nalias b='y'";
    let file = AliasFile::parse(no_newline);
    assert_eq!(names(&file).len(), 2);
    assert_eq!(file.serialize(), format!("{no_newline}\n"));
    let crlf = "alias a='x'\r\nalias b='y'\r\n";
    let file = AliasFile::parse(crlf);
    assert!(file.aliases().is_empty());
    assert_eq!(file.serialize(), crlf);
    assert_eq!(AliasFile::parse("").serialize(), "");
    assert_eq!(AliasFile::parse("\n\n").serialize(), "\n\n");
}
