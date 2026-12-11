use std::collections::HashSet;

use serde_json::Value;

use crate::specs::{Arg, Generator, Spec, Templates};

pub const SSH_HOSTS: &str = "rustle:ssh-hosts";
pub const MAKE_TARGETS: &str = "rustle:make-targets";
const MAX_GENERATED: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Generated {
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Parser {
    Split(String),
    Lines,
    GitBranches,
    GitRemotes,
    GitCommits,
    GitStatus,
    GitStashes,
    GitAliases,
    JsonLines,
    PackageScripts,
    CargoMetadata,
    CargoFeatures,
    KubeNames,
    TmuxNames,
    GhPulls,
    SshHosts,
    MakeTargets,
}

/// Tells whether Rustle can read a generator's output.
///
/// # Arguments
/// * `generator` - The generator.
///
/// # Returns
/// True for split-only generators and the hand-ported ones.
pub fn runnable(generator: &Generator) -> bool {
    parser(generator).is_some()
}

/// Adds the generators Rustle provides itself for commands whose spec computes values in code.
///
/// # Arguments
/// * `root` - The command's spec.
/// * `arg` - The argument being completed.
///
/// # Returns
/// The extra generator, if any.
pub fn builtin(root: &Spec, arg: &Arg) -> Option<Generator> {
    let named = |name: &str| root.names.iter().any(|known| known == name);
    let arg_name = arg.name.as_deref().unwrap_or_default();
    let script = if named("ssh") && arg_name.contains("hostname") {
        SSH_HOSTS
    } else if named("make") && arg_name == "target" {
        MAKE_TARGETS
    } else {
        return None;
    };
    Some(Generator {
        script: vec![script.to_string()],
        split: None,
        templates: Templates::default(),
        post: true,
    })
}

/// Turns a generator's output into values.
///
/// # Arguments
/// * `generator` - The generator that ran.
/// * `output` - What it printed.
/// * `arg` - The argument's name, which picks the targets of shared scripts such as `cargo metadata`.
///
/// # Returns
/// Values in the order the output gave them, each name once.
pub fn parse(generator: &Generator, output: &str, arg: &str) -> Vec<Generated> {
    let Some(parser) = parser(generator) else {
        return Vec::new();
    };
    let found = match parser {
        Parser::Split(separator) => output
            .split(separator.as_str())
            .map(|part| plain(part.trim()))
            .collect(),
        Parser::Lines => lines(output).map(plain).collect(),
        Parser::GitBranches => lines(output).filter_map(branch).map(plain).collect(),
        Parser::GitRemotes => lines(output)
            .filter_map(|line| split_first(line, "\t"))
            .collect(),
        Parser::GitCommits => lines(output)
            .filter_map(|line| split_first(line, " "))
            .collect(),
        Parser::GitStatus => lines(output).filter_map(status).collect(),
        Parser::GitStashes => lines(output)
            .filter_map(|line| split_first(line, ": "))
            .collect(),
        Parser::GitAliases => lines(output)
            .filter_map(|line| split_first(line.strip_prefix("alias.")?, " "))
            .collect(),
        Parser::JsonLines => lines(output).filter_map(json_line).collect(),
        Parser::PackageScripts => object_entries(output, "scripts"),
        Parser::CargoMetadata => cargo_targets(output, arg),
        Parser::CargoFeatures => object_entries(output, "features")
            .into_iter()
            .map(|feature| plain(&feature.name))
            .collect(),
        Parser::KubeNames => lines(output)
            .map(|line| plain(line.rsplit_once('/').map_or(line, |(_, name)| name)))
            .collect(),
        Parser::TmuxNames => lines(output)
            .filter_map(|line| split_first(line, ": "))
            .collect(),
        Parser::GhPulls => gh_pulls(output),
        Parser::SshHosts => ssh_hosts(output),
        Parser::MakeTargets => make_targets(output),
    };
    unique(found)
}

/// Picks how a generator's output is read.
///
/// # Arguments
/// * `generator` - The generator.
///
/// # Returns
/// The parser, or `None` when the spec needs code Rustle does not have.
fn parser(generator: &Generator) -> Option<Parser> {
    if generator.script.is_empty() {
        return None;
    }
    if !generator.post {
        return Some(Parser::Split(
            generator.split.clone().unwrap_or_else(|| "\n".to_string()),
        ));
    }
    let script: Vec<&str> = generator.script.iter().map(String::as_str).collect();
    let parser = match script.as_slice() {
        [SSH_HOSTS] => Parser::SshHosts,
        [MAKE_TARGETS] => Parser::MakeTargets,
        ["git", rest @ ..] => match rest
            .iter()
            .find(|word| !word.starts_with('-'))
            .copied()
            .unwrap_or_default()
        {
            "branch" => Parser::GitBranches,
            "remote" => Parser::GitRemotes,
            "tag" | "diff" => Parser::Lines,
            "log" | "rev-list" => Parser::GitCommits,
            "status" => Parser::GitStatus,
            "stash" => Parser::GitStashes,
            "config" if rest.contains(&"^alias.") => Parser::GitAliases,
            _ => return None,
        },
        ["docker" | "podman", ..] if script.contains(&"{{ json . }}") => Parser::JsonLines,
        ["bash", "-c", body] if body.ends_with("cat package.json") => Parser::PackageScripts,
        ["cargo", "metadata", ..] => Parser::CargoMetadata,
        ["cargo", "read-manifest"] => Parser::CargoFeatures,
        ["rustc", "--print", "target-list"] => Parser::Lines,
        [
            "brew",
            "list" | "formulae" | "casks" | "outdated" | "tap",
            ..,
        ] => Parser::Lines,
        ["kubectl", ..] => Parser::KubeNames,
        ["tmux", "ls" | "lsw" | "lsc", ..] => Parser::TmuxNames,
        ["gh", "pr", "list", ..] => Parser::GhPulls,
        _ => return None,
    };
    Some(parser)
}

/// Lists the non-blank lines of an output, trimmed.
///
/// # Arguments
/// * `output` - The output.
///
/// # Returns
/// The lines.
fn lines(output: &str) -> impl Iterator<Item = &str> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
}

/// Builds a value without a description.
///
/// # Arguments
/// * `name` - The value.
///
/// # Returns
/// The value.
fn plain(name: &str) -> Generated {
    Generated {
        name: name.to_string(),
        description: None,
    }
}

/// Splits a line into a value and the description after the first separator.
///
/// # Arguments
/// * `line` - The line.
/// * `separator` - What ends the value.
///
/// # Returns
/// The value, described by the rest of the line when there is one.
fn split_first(line: &str, separator: &str) -> Option<Generated> {
    let (name, rest) = line.split_once(separator).unwrap_or((line, ""));
    let name = name.trim();
    let rest = rest.trim();
    (!name.is_empty()).then(|| Generated {
        name: name.to_string(),
        description: (!rest.is_empty()).then(|| rest.to_string()),
    })
}

/// Reads a branch from `git branch` output, dropping markers, `remotes/` and symbolic refs.
///
/// # Arguments
/// * `line` - The trimmed line.
///
/// # Returns
/// The branch name.
fn branch(line: &str) -> Option<&str> {
    let name = line.trim_start_matches(['*', '+']).trim();
    if name.starts_with('(') || name.contains(" -> ") || name.is_empty() {
        return None;
    }
    Some(name.strip_prefix("remotes/").unwrap_or(name))
}

/// Reads a path from `git status --short`, keeping the new name of a rename.
///
/// # Arguments
/// * `line` - The untrimmed status line.
///
/// # Returns
/// The path, described by its status letters.
fn status(line: &str) -> Option<Generated> {
    let (code, path) = line.split_once(' ')?;
    let path = path.trim();
    let path = path.rsplit_once(" -> ").map_or(path, |(_, new)| new);
    (!path.is_empty()).then(|| Generated {
        name: path.trim_matches('"').to_string(),
        description: Some(code.to_string()),
    })
}

/// Reads a container, image, volume or other object from a `--format '{{ json . }}'` line.
///
/// # Arguments
/// * `line` - One JSON object.
///
/// # Returns
/// Its name with a short description.
fn json_line(line: &str) -> Option<Generated> {
    let value: Value = serde_json::from_str(line).ok()?;
    let field = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty() && *text != "<none>")
    };
    if let Some(names) = field("Names") {
        let name = names.split(',').next().unwrap_or(names);
        let description = [field("Image"), field("Status")]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        return Some(Generated {
            name: name.to_string(),
            description: (!description.is_empty()).then_some(description),
        });
    }
    if let Some(repository) = field("Repository") {
        let name = match field("Tag") {
            Some(tag) => format!("{repository}:{tag}"),
            None => repository.to_string(),
        };
        return Some(Generated {
            name,
            description: field("Size").map(str::to_string),
        });
    }
    let name = field("Name").or_else(|| field("ID"))?;
    Some(Generated {
        name: name.to_string(),
        description: field("Driver")
            .or_else(|| field("Description"))
            .map(str::to_string),
    })
}

/// Lists the keys of a top-level JSON object field, described by their string values.
///
/// # Arguments
/// * `output` - A JSON document.
/// * `key` - The object field, such as `scripts`.
///
/// # Returns
/// The entries in document order.
fn object_entries(output: &str, key: &str) -> Vec<Generated> {
    let Ok(value) = serde_json::from_str::<Value>(output) else {
        return Vec::new();
    };
    let Some(object) = value.get(key).and_then(Value::as_object) else {
        return Vec::new();
    };
    object
        .iter()
        .map(|(name, value)| Generated {
            name: name.clone(),
            description: value.as_str().map(str::to_string),
        })
        .collect()
}

/// Reads packages or targets from `cargo metadata`, by what the argument asks for.
///
/// # Arguments
/// * `output` - The metadata JSON.
/// * `arg` - The argument name: `bin`, `example`, `test`, `bench`, or a package.
///
/// # Returns
/// Target names of that kind, or package names.
fn cargo_targets(output: &str, arg: &str) -> Vec<Generated> {
    let Ok(value) = serde_json::from_str::<Value>(output) else {
        return Vec::new();
    };
    let packages = value
        .get("packages")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let kind = ["bin", "example", "test", "bench"]
        .into_iter()
        .find(|kind| arg.contains(kind));
    let Some(kind) = kind else {
        return packages
            .iter()
            .filter_map(|package| package.get("name")?.as_str())
            .map(plain)
            .collect();
    };
    packages
        .iter()
        .flat_map(|package| {
            package
                .get("targets")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
        })
        .filter(|target| {
            target
                .get("kind")
                .and_then(Value::as_array)
                .is_some_and(|kinds| kinds.iter().any(|known| known.as_str() == Some(kind)))
        })
        .filter_map(|target| target.get("name")?.as_str())
        .map(plain)
        .collect()
}

/// Reads pull requests from `gh pr list --json`.
///
/// # Arguments
/// * `output` - The JSON array.
///
/// # Returns
/// Numbers described by their titles.
fn gh_pulls(output: &str) -> Vec<Generated> {
    let Ok(Value::Array(pulls)) = serde_json::from_str::<Value>(output) else {
        return Vec::new();
    };
    pulls
        .iter()
        .filter_map(|pull| {
            Some(Generated {
                name: pull.get("number")?.as_u64()?.to_string(),
                description: pull
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            })
        })
        .collect()
}

/// Lists the concrete host aliases of an SSH config file.
///
/// # Arguments
/// * `output` - The config text.
///
/// # Returns
/// Hosts without wildcards or negations.
fn ssh_hosts(output: &str) -> Vec<Generated> {
    lines(output)
        .filter_map(|line| {
            let (keyword, rest) = line.split_once(char::is_whitespace)?;
            keyword.eq_ignore_ascii_case("host").then_some(rest)
        })
        .flat_map(str::split_whitespace)
        .filter(|host| !host.contains(['*', '?', '!']))
        .map(plain)
        .collect()
}

/// Lists the explicit targets of a makefile.
///
/// # Arguments
/// * `output` - The makefile text.
///
/// # Returns
/// Targets other than special (`.PHONY`), pattern (`%`) and variable lines.
fn make_targets(output: &str) -> Vec<Generated> {
    output
        .lines()
        .filter(|line| !line.starts_with(['\t', ' ', '#', '.']))
        .filter_map(|line| {
            let (targets, rest) = line.split_once(':')?;
            (!rest.starts_with('=') && !targets.contains(['=', '%', '$'])).then_some(targets)
        })
        .flat_map(str::split_whitespace)
        .map(plain)
        .collect()
}

/// Drops repeated names and caps the list.
///
/// # Arguments
/// * `found` - Values in output order.
///
/// # Returns
/// The first occurrence of each name, at most two thousand.
fn unique(found: Vec<Generated>) -> Vec<Generated> {
    let mut seen = HashSet::new();
    found
        .into_iter()
        .filter(|value| !value.name.is_empty() && seen.insert(value.name.clone()))
        .take(MAX_GENERATED)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(script: &[&str]) -> Generator {
        Generator {
            script: script.iter().map(|word| word.to_string()).collect(),
            split: None,
            templates: Templates::default(),
            post: true,
        }
    }

    fn names(generator: &Generator, output: &str, arg: &str) -> Vec<String> {
        parse(generator, output, arg)
            .into_iter()
            .map(|value| value.name)
            .collect()
    }

    fn described(generator: &Generator, output: &str) -> Vec<(String, Option<String>)> {
        parse(generator, output, "")
            .into_iter()
            .map(|value| (value.name, value.description))
            .collect()
    }

    fn pair(name: &str, description: &str) -> (String, Option<String>) {
        (name.to_string(), Some(description.to_string()))
    }

    #[test]
    fn git_outputs_become_branches_remotes_commits_and_paths() {
        let branches = post(&["git", "--no-optional-locks", "branch", "-a", "--no-color"]);
        let output = "* main\n  feature/x\n+ worktree\n  (HEAD detached at 1a2b)\n  remotes/origin/HEAD -> origin/main\n  remotes/origin/main\n  remotes/origin/dev\n";
        assert_eq!(
            names(&branches, output, ""),
            ["main", "feature/x", "worktree", "origin/main", "origin/dev"]
        );
        let remotes = post(&["git", "--no-optional-locks", "remote", "-v"]);
        assert_eq!(
            described(
                &remotes,
                "origin\tgit@host:a.git (fetch)\norigin\tgit@host:a.git (push)\nup\thttps://x (fetch)\n"
            ),
            [
                pair("origin", "git@host:a.git (fetch)"),
                pair("up", "https://x (fetch)")
            ]
        );
        let log = post(&["git", "--no-optional-locks", "log", "--oneline"]);
        assert_eq!(
            described(&log, "1a2b3c4 Fix the thing\n5d6e7f8 Start\n"),
            [pair("1a2b3c4", "Fix the thing"), pair("5d6e7f8", "Start")]
        );
        let status = post(&["git", "--no-optional-locks", "status", "--short"]);
        assert_eq!(
            described(&status, " M src/a.rs\n?? new.txt\nR  old.rs -> new.rs\n"),
            [
                pair("src/a.rs", "M"),
                pair("new.txt", "??"),
                pair("new.rs", "R")
            ]
        );
        let stash = post(&["git", "--no-optional-locks", "stash", "list"]);
        assert_eq!(
            described(&stash, "stash@{0}: WIP on main: 1a2b fix\n"),
            [pair("stash@{0}", "WIP on main: 1a2b fix")]
        );
        let aliases = post(&[
            "git",
            "--no-optional-locks",
            "config",
            "--get-regexp",
            "^alias.",
        ]);
        assert_eq!(
            described(&aliases, "alias.co checkout\nalias.lg log --graph\n"),
            [pair("co", "checkout"), pair("lg", "log --graph")]
        );
        let tags = post(&["git", "--no-optional-locks", "tag", "--list"]);
        assert_eq!(names(&tags, "v2\nv1\n", ""), ["v2", "v1"]);
        assert!(!runnable(&post(&["git", "worktree", "list"])));
    }

    #[test]
    fn json_outputs_become_containers_images_scripts_and_targets() {
        let containers = post(&["docker", "ps", "--format", "{{ json . }}"]);
        assert_eq!(
            described(
                &containers,
                "{\"Names\":\"web,alias\",\"Image\":\"nginx\",\"Status\":\"Up 2 hours\"}\nnot json\n"
            ),
            [pair("web", "nginx · Up 2 hours")]
        );
        let images = post(&["docker", "image", "ls", "--format", "{{ json . }}"]);
        assert_eq!(
            names(
                &images,
                "{\"Repository\":\"nginx\",\"Tag\":\"latest\"}\n{\"Repository\":\"app\",\"Tag\":\"<none>\"}\n{\"Name\":\"vol\"}\n",
                ""
            ),
            ["nginx:latest", "app", "vol"]
        );
        let package = post(&[
            "bash",
            "-c",
            "until [[ -f package.json ]] || [[ $PWD = '/' ]]; do cd ..; done; cat package.json",
        ]);
        assert_eq!(
            described(
                &package,
                "{\"name\":\"x\",\"scripts\":{\"dev\":\"vite\",\"build\":\"vite build\"}}"
            ),
            [pair("dev", "vite"), pair("build", "vite build")]
        );
        let metadata = post(&["cargo", "metadata", "--format-version", "1", "--no-deps"]);
        let output = "{\"packages\":[{\"name\":\"app\",\"targets\":[{\"name\":\"app\",\"kind\":[\"bin\"]},{\"name\":\"demo\",\"kind\":[\"example\"]}]},{\"name\":\"lib\",\"targets\":[{\"name\":\"lib\",\"kind\":[\"lib\"]}]}]}";
        assert_eq!(names(&metadata, output, "package"), ["app", "lib"]);
        assert_eq!(names(&metadata, output, "bin"), ["app"]);
        assert_eq!(names(&metadata, output, "example"), ["demo"]);
        let manifest = post(&["cargo", "read-manifest"]);
        assert_eq!(
            names(
                &manifest,
                "{\"features\":{\"default\":[\"a\"],\"a\":[]}}",
                ""
            ),
            ["default", "a"]
        );
        let pulls = post(&["gh", "pr", "list", "--json=number,title,headRefName,state"]);
        assert_eq!(
            described(&pulls, "[{\"number\":12,\"title\":\"Add menu\"}]"),
            [pair("12", "Add menu")]
        );
        assert!(names(&package, "{ broken", "").is_empty());
    }

    #[test]
    fn line_outputs_split_and_builtins_read_ssh_and_make_files() {
        let split = Generator {
            split: Some(",".to_string()),
            post: false,
            ..post(&["tool", "list"])
        };
        assert_eq!(names(&split, "a, b,,a ,c", ""), ["a", "b", "c"]);
        let pods = post(&["kubectl", "get", "pods", "-o", "name"]);
        assert_eq!(names(&pods, "pod/web\npod/db\n", ""), ["web", "db"]);
        let sessions = post(&["tmux", "ls"]);
        assert_eq!(
            described(&sessions, "work: 2 windows (created Mon)\n"),
            [pair("work", "2 windows (created Mon)")]
        );
        let brew = post(&["brew", "list", "-1"]);
        assert_eq!(names(&brew, "git\nnode\n", ""), ["git", "node"]);
        let ssh = Spec {
            names: vec!["ssh".to_string()],
            ..Spec::default()
        };
        let host_arg = Arg {
            name: Some("user@hostname".to_string()),
            ..Arg::default()
        };
        let hosts = builtin(&ssh, &host_arg).unwrap();
        assert_eq!(hosts.script, [SSH_HOSTS]);
        assert_eq!(
            names(
                &hosts,
                "Host web db\n  HostName 10.0.0.1\nHost *.internal !bad\nhost lower\nMatch all\n",
                ""
            ),
            ["web", "db", "lower"]
        );
        let make = Spec {
            names: vec!["make".to_string()],
            ..Spec::default()
        };
        let target_arg = Arg {
            name: Some("target".to_string()),
            ..Arg::default()
        };
        let targets = builtin(&make, &target_arg).unwrap();
        assert_eq!(
            names(
                &targets,
                ".PHONY: build\nCC := cc\nbuild test: deps\n\techo hi\n%.o: %.c\n$(OUT): x\ndeps:\n# note: x\n",
                ""
            ),
            ["build", "test", "deps"]
        );
        assert!(builtin(&make, &host_arg).is_none());
        assert!(!runnable(&post(&["heroku", "apps", "--json"])));
        assert!(!runnable(&Generator::default()));
    }
}
