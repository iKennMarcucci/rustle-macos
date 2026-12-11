#![allow(clippy::unwrap_used, clippy::expect_used)]

use rustle_shell::{Dialect, SpanKind, analyze};

const ZSH: Dialect = Dialect {
    zsh: true,
    comments: false,
};
const ZSH_COMMENTS: Dialect = Dialect {
    zsh: true,
    comments: true,
};
const BASH: Dialect = Dialect {
    zsh: false,
    comments: true,
};

const COMPLETENESS: &str = include_str!("fixtures/completeness.txt");

fn spans(text: &str, dialect: Dialect) -> String {
    analyze(text, dialect)
        .spans
        .iter()
        .map(|span| {
            let tag = match span.kind {
                SpanKind::Command => "C",
                SpanKind::Function => "F",
                SpanKind::Argument => "A",
                SpanKind::Option => "O",
                SpanKind::Keyword => "K",
                SpanKind::Assignment => "V",
                SpanKind::String => "S",
                SpanKind::Expansion => "E",
                SpanKind::Operator => "P",
                SpanKind::Redirection => "R",
                SpanKind::Heredoc => "H",
                SpanKind::Comment => "#",
            };
            format!("{tag}:{}", &text[span.range.clone()])
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn commands(text: &str, dialect: Dialect) -> Vec<String> {
    analyze(text, dialect)
        .commands
        .iter()
        .map(|word| {
            word.name
                .clone()
                .unwrap_or_else(|| format!("<{}>", &text[word.range.clone()]))
        })
        .collect()
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }
        match characters.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

#[test]
fn completeness_matches_interactive_zsh_and_bash() {
    let cases: Vec<(String, bool, bool)> = COMPLETENESS
        .lines()
        .map(|line| {
            (
                unescape(&line[4..]),
                line.starts_with('+'),
                &line[2..3] == "+",
            )
        })
        .collect();
    assert!(cases.len() > 100);
    let wrong: Vec<_> = cases
        .iter()
        .filter(|(text, zsh, bash)| {
            analyze(text, ZSH).complete != *zsh || analyze(text, BASH).complete != *bash
        })
        .collect();
    assert!(wrong.is_empty(), "wrong completeness: {wrong:#?}");
}

#[test]
fn words_get_painted_by_role() {
    assert_eq!(
        spans(
            "git commit -m \"fix $USER\" 'x' > out.txt 2>&1 | grep -v x # note",
            BASH
        ),
        "C:git A:commit O:-m S:\"fix  E:$USER S:\" S:'x' R:> A:out.txt R:2>& A:1 P:| C:grep O:-v A:x #:# note"
    );
    assert_eq!(
        spans("echo a # b", ZSH),
        "C:echo A:a A:# A:b",
        "zsh without interactivecomments reads # as a word"
    );
    assert_eq!(spans("echo a # b", ZSH_COMMENTS), "C:echo A:a #:# b");
}

#[test]
fn keywords_assignments_and_conditions() {
    let text = "FOO=1 BAR=$x env -i make; if [[ -f a && $b ]]; then echo; fi";
    assert_eq!(
        spans(text, BASH),
        "V:FOO= A:1 V:BAR= E:$x C:env O:-i A:make P:; K:if K:[[ O:-f A:a P:&& E:$b K:]] P:; K:then C:echo P:; K:fi"
    );
    assert_eq!(commands(text, BASH), vec!["env", "echo"]);
    assert_eq!(
        commands("sudo FOO=1 nohup time ls", ZSH),
        vec!["sudo", "nohup", "ls"]
    );
    assert_eq!(commands("a=(x y) b+=(z) c", BASH), vec!["c"]);
}

#[test]
fn heredocs_cover_their_bodies() {
    let text = "cat <<'EOF' | wc -l\nhello $x\nEOF\necho done";
    assert_eq!(
        spans(text, BASH),
        "C:cat R:<< H:'EOF' P:| C:wc O:-l H:hello $x\nEOF\n C:echo A:done"
    );
    assert_eq!(commands(text, BASH), vec!["cat", "wc", "echo"]);
    assert!(analyze(text, BASH).complete);
}

#[test]
fn substitutions_are_nested_command_lists() {
    let text = "echo \"$(git rev-parse --short HEAD)\" `date` $((1 + 2)) ${HOME:-/} <(ls)";
    assert_eq!(
        spans(text, ZSH),
        "C:echo S:\" E:$( C:git A:rev-parse O:--short A:HEAD E:) S:\" E:` C:date E:` E:$((1 + 2)) E:${HOME:-/} E:<( C:ls E:)"
    );
    assert_eq!(commands(text, ZSH), vec!["echo", "git", "date", "ls"]);
}

#[test]
fn functions_case_and_loops() {
    let text = "f() { ls; }; function g { :; }; case $1 in a|b) echo;; *) pwd;; esac";
    assert_eq!(
        spans(text, BASH),
        "F:f P:() K:{ C:ls P:; K:} P:; K:function F:g K:{ C:: P:; K:} P:; K:case E:$1 K:in A:a P:| A:b P:) C:echo P:;; A:* P:) C:pwd P:;; K:esac"
    );
    assert_eq!(commands(text, BASH), vec!["ls", ":", "echo", "pwd"]);
    assert_eq!(
        spans("for f in *.rs; do wc -l \"$f\"; done", BASH),
        "K:for V:f K:in A:*.rs P:; K:do C:wc O:-l S:\" E:$f S:\" P:; K:done"
    );
    assert_eq!(commands("for x (a b) print $x", ZSH), vec!["print"]);
    assert_eq!(
        commands("while read -r l; do :; done < f", BASH),
        vec!["read", ":"]
    );
}

#[test]
fn quoting_and_escapes_shape_the_command_name() {
    assert_eq!(
        commands("\\ls; 'git' st; \"ec\"ho; $EDITOR x; ~/bin/t", BASH),
        vec!["ls", "git", "echo", "<$EDITOR>", "~/bin/t"]
    );
    assert_eq!(
        commands("ls *.(c|h); print -l *(.)", ZSH),
        vec!["ls", "print"]
    );
    assert_eq!(commands("[[ a || b ]] && c", BASH), vec!["c"]);
}

#[test]
fn any_input_gives_ordered_spans_on_character_boundaries() {
    let pieces = [
        "\"", "'", "$(", ")", "(", "\\", "é", "🦀", "<<", "EOF", "\n", "{", "}", "((", "[[", "]]",
        "case", " in ", ";;", "esac", "#", " ", "`", "${", "|", "&&", "x=", "for", "do", "done",
        "$'", "<(", "f()", "\t", ">",
    ];
    let mut seed = 0x2545_f491_u64;
    for _ in 0..4000 {
        let mut text = String::new();
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let length = (seed >> 59) as usize + 1;
        for _ in 0..length {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            text.push_str(pieces[(seed >> 33) as usize % pieces.len()]);
        }
        for dialect in [ZSH, BASH] {
            let analysis = analyze(&text, dialect);
            let mut end = 0;
            for span in &analysis.spans {
                assert!(span.range.start >= end, "overlap in {text:?}: {analysis:?}");
                assert!(span.range.end <= text.len());
                assert!(text.is_char_boundary(span.range.start));
                assert!(text.is_char_boundary(span.range.end));
                end = span.range.end;
            }
            for word in &analysis.commands {
                assert!(text.get(word.range.clone()).is_some());
            }
        }
    }
}
