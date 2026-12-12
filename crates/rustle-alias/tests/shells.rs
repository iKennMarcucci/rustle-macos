#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

mod support;

use support::TRICKY_VALUES;

use rustle_alias::{Alias, AliasFile, MAX_VALUE, alias_line, aliases_path, with_rc_line};

const ZSH: &str = "/bin/zsh";
const BASH: &str = "/bin/bash";
const RECORD: char = '\u{1e}';

struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!("rustle-alias-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join(".config/rustle")).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.0.join(name), text).unwrap();
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn values() -> Vec<String> {
    TRICKY_VALUES
        .iter()
        .map(|value| (*value).to_string())
        .chain([format!("echo {}", "v".repeat(MAX_VALUE - 5))])
        .collect()
}

fn shell(program: &str, home: &Path, args: &[&str]) -> Output {
    Command::new(program)
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .env("TERM", "dumb")
        .output()
        .unwrap()
}

fn aliases_file(home: &Home, entries: &[(String, String)]) -> PathBuf {
    let mut file = AliasFile::default();
    for (name, value) in entries {
        file.upsert(None, Alias::new(name, value, Some("note")))
            .unwrap();
    }
    let path = aliases_path(&home.0);
    fs::write(&path, file.serialize()).unwrap();
    path
}

#[test]
fn zsh_and_bash_read_back_every_value_rustle_writes() {
    let home = Home::new("values");
    let entries: Vec<(String, String)> = values()
        .into_iter()
        .enumerate()
        .map(|(index, value)| (format!("t{index}"), value))
        .collect();
    let path = aliases_file(&home, &entries);
    let file = path.to_str().unwrap();
    let names: Vec<&str> = entries.iter().map(|(name, _)| name.as_str()).collect();
    let script = format!(
        "source \"$1\" || exit 9; for n in {}; do print -rn -- \"${{aliases[$n]}}\"; print -n '\\x1e'; done",
        names.join(" ")
    );
    let zsh = shell(ZSH, &home.0, &["-f", "-c", &script, "zsh", file]);
    assert!(
        zsh.status.success(),
        "{}",
        String::from_utf8_lossy(&zsh.stderr)
    );
    assert!(
        zsh.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&zsh.stderr)
    );
    let read: Vec<String> = String::from_utf8(zsh.stdout)
        .unwrap()
        .split(RECORD)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect();
    let expected: Vec<String> = entries.iter().map(|(_, value)| value.clone()).collect();
    assert_eq!(read, expected);
    let script = format!(". \"$1\" || exit 9; alias {}", names.join(" "));
    let bash = shell(
        BASH,
        &home.0,
        &["--norc", "--noprofile", "-c", &script, "bash", file],
    );
    assert!(
        bash.status.success(),
        "{}",
        String::from_utf8_lossy(&bash.stderr)
    );
    let printed = String::from_utf8(bash.stdout).unwrap();
    let lines: Vec<&str> = printed.lines().collect();
    let canonical: Vec<String> = entries
        .iter()
        .map(|(name, value)| alias_line(name, value))
        .collect();
    assert_eq!(lines, canonical);
}

#[test]
fn the_startup_line_brings_the_aliases_to_plain_zsh_and_bash_login_shells() {
    let home = Home::new("rc");
    aliases_file(
        &home,
        &[(
            "rustlegs".to_string(),
            "echo from-rustle 'it'\\''s'".to_string(),
        )],
    );
    home.write(".zshrc", &with_rc_line("export KEEP=1\n"));
    home.write(".bash_profile", &with_rc_line(""));
    let zsh = shell(ZSH, &home.0, &["-i", "-c", "rustlegs"]);
    assert_eq!(
        String::from_utf8_lossy(&zsh.stdout),
        "from-rustle it's\n",
        "{}",
        String::from_utf8_lossy(&zsh.stderr)
    );
    let bash = shell(BASH, &home.0, &["-l", "-i", "-c", "rustlegs"]);
    assert_eq!(
        String::from_utf8_lossy(&bash.stdout),
        "from-rustle it's\n",
        "{}",
        String::from_utf8_lossy(&bash.stderr)
    );
    fs::remove_file(aliases_path(&home.0)).unwrap();
    let zsh = shell(ZSH, &home.0, &["-i", "-c", "echo $KEEP"]);
    assert_eq!(String::from_utf8_lossy(&zsh.stdout), "1\n");
    assert!(!String::from_utf8_lossy(&zsh.stderr).contains("aliases.sh"));
    let bash = shell(BASH, &home.0, &["-l", "-i", "-c", "echo ok"]);
    assert_eq!(String::from_utf8_lossy(&bash.stdout), "ok\n");
    assert!(!String::from_utf8_lossy(&bash.stderr).contains("aliases.sh"));
}
