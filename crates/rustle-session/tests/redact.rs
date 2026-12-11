#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use rustle_session::Redactor;

fn hidden(text: &str) -> String {
    Redactor::default().text(text)
}

#[test]
fn provider_tokens_are_hidden_only_as_whole_words() {
    let aws = "id AKIAIOSFODNN7EXAMPLE end";
    assert_eq!(hidden(aws), format!("id {} end", "*".repeat(20)));
    for kept in [
        "xAKIAIOSFODNN7EXAMPLE",
        "AKIAIOSFODNN7EXAMPLEX",
        "AKIAiosfodnn7example",
    ] {
        assert_eq!(hidden(kept), kept);
    }
    let github = format!("ghp_{}", "a1B2".repeat(9));
    assert_eq!(
        hidden(&format!("t={github};")),
        format!("t={};", "*".repeat(40))
    );
    let pat = format!("github_pat_{}", "Ab_1".repeat(8));
    assert_eq!(hidden(&pat), "*".repeat(pat.len()));
    assert_eq!(hidden("ghp_short"), "ghp_short");
    let slack = "xoxb-1234567890-abcdefghij";
    assert_eq!(hidden(slack), "*".repeat(slack.len()));
}

#[test]
fn jwts_bearer_tokens_and_url_passwords_are_hidden() {
    let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2lnbmF0dXJl";
    assert_eq!(
        hidden(&format!("jwt {jwt}")),
        format!("jwt {}", "*".repeat(jwt.len()))
    );
    assert_eq!(hidden("eyJabc.notjwt.x"), "eyJabc.notjwt.x");
    assert_eq!(
        hidden("Authorization: Bearer abcdefgh12345"),
        "Authorization: Bearer *************"
    );
    assert_eq!(hidden("bearer short"), "bearer short");
    assert_eq!(
        hidden("psql postgres://admin:hunter2@db.local:5432/app"),
        "psql postgres://admin:*******@db.local:5432/app"
    );
    assert_eq!(
        hidden("open https://example.com:8080/x@y"),
        "open https://example.com:8080/x@y"
    );
}

#[test]
fn values_of_secret_looking_keys_are_hidden() {
    let cases = [
        ("export GITHUB_TOKEN=abc123", "export GITHUB_TOKEN=******"),
        ("DB_PASSWORD='p a s s' next", "DB_PASSWORD='*******' next"),
        (
            r#"{"password": "x1", "user": "kenn"}"#,
            r#"{"password": "**", "user": "kenn"}"#,
        ),
        ("tool --password=foo -v", "tool --password=*** -v"),
        ("api_key: k1", "api_key: **"),
        ("apiKey=k2", "apiKey=**"),
        ("url?token=abc&page=2", "url?token=***&page=2"),
        ("password=ñandú end", "password=***** end"),
        ("max_tokens=100", "max_tokens=100"),
        ("Password:", "Password:"),
        ("TOKEN=$SECRET_VALUE", "TOKEN=$SECRET_VALUE"),
        ("if [ $token == x ]", "if [ $token == x ]"),
        ("token != other", "token != other"),
        ("ls -la", "ls -la"),
    ];
    for (input, expected) in cases {
        assert_eq!(hidden(input), expected, "{input}");
    }
}

#[test]
fn private_key_bodies_and_user_literals_are_hidden() {
    let key =
        "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\nBBBB\n-----END OPENSSH PRIVATE KEY-----\nok";
    assert_eq!(
        hidden(key),
        "-----BEGIN OPENSSH PRIVATE KEY-----\n****\n****\n-----END OPENSSH PRIVATE KEY-----\nok"
    );
    let redactor = Redactor::new(vec!["corp-internal".to_string(), String::new()]);
    assert_eq!(
        redactor.text("ssh corp-internal.host"),
        "ssh *************.host"
    );
    assert!(redactor.ranges("nothing here").is_empty());
}

#[test]
fn blocks_are_redacted_in_the_command_output_and_links() {
    let output = "\x1b]8;;https://x.test/?token=s3cr3t\x1b\\link\x1b]8;;\x1b\\ password=hunter2\r\n-----BEGIN RSA PRIVATE KEY-----\r\nMIIEsecret\r\n-----END RSA PRIVATE KEY-----\r\nplain ñ line\r\n";
    let mut block = support::block("export API_TOKEN=abc", output);
    Redactor::default().block(&mut block);
    assert_eq!(block.info.command, "export API_TOKEN=***");
    let texts: Vec<&str> = block.lines.iter().map(|line| line.text()).collect();
    assert_eq!(texts[0], "link password=*******");
    assert!(block.lines[0].hyperlinks().is_empty());
    assert_eq!(texts[1], "-----BEGIN RSA PRIVATE KEY-----");
    assert_eq!(texts[2], "**********");
    assert_eq!(texts[3], "-----END RSA PRIVATE KEY-----");
    assert_eq!(texts[4], "plain ñ line");
}
