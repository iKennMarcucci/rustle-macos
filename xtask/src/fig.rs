use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use rustle_editor::specs::{Arg, Generator, Opt, Spec, Suggestion, Templates, encode};
use rustle_store::lzfse_encode;
use serde_json::Value;

use crate::util::{XResult, io_context, workspace_root};

pub const SPECS_PATH: &str = "assets/specs/specs.bin";
const EXPORTER: &str = "xtask/fig/export.mjs";
const MIN_NODE: u32 = 22;

/// Converts the Fig specs of an unpacked `@withfig/autocomplete` package into the committed spec pack.
///
/// # Arguments
/// * `package` - The unpacked npm package (the folder holding `build/`).
///
/// # Errors
/// Returns an error when Node is missing or too old, the export fails or the pack cannot be written.
pub fn import(package: &Path) -> XResult<()> {
    let build = fs::canonicalize(package.join("build")).map_err(io_context("find build/"))?;
    let root = workspace_root();
    let exporter = root.join(EXPORTER);
    check_node()?;
    let output = Command::new("node")
        .arg("--permission")
        .arg(format!("--allow-fs-read={}", build.display()))
        .arg(format!("--allow-fs-read={}", exporter.display()))
        .arg(&exporter)
        .arg(&build)
        .current_dir(&root)
        .output()
        .map_err(|error| format!("cannot start node: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "the exporter failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let skipped = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8(output.stdout).map_err(|_| "the export is not UTF-8")?;
    let entries = parse(&stdout)?;
    let pack = encode(&entries, lzfse_encode);
    let target: PathBuf = root.join(SPECS_PATH);
    if let Some(folder) = target.parent() {
        fs::create_dir_all(folder).map_err(io_context("create assets/specs"))?;
    }
    fs::write(&target, &pack).map_err(io_context("write the spec pack"))?;
    for line in skipped.lines() {
        println!("{line}");
    }
    println!(
        "fig-import: {} specs, {} KB of JSON, pack {} KB at {}",
        entries.len(),
        stdout.len() / 1024,
        pack.len() / 1024,
        target.display()
    );
    Ok(())
}

/// Checks that Node is new enough for its permission model.
///
/// # Errors
/// Returns an error when Node is missing or older than version 22.
fn check_node() -> XResult<()> {
    let output = Command::new("node")
        .arg("--version")
        .output()
        .map_err(|_| "Node.js is needed only for fig-import; install Node 22 or later")?;
    let version = String::from_utf8_lossy(&output.stdout);
    let major = version
        .trim()
        .trim_start_matches('v')
        .split('.')
        .next()
        .and_then(|major| major.parse::<u32>().ok())
        .unwrap_or(0);
    if major < MIN_NODE {
        return Err(format!(
            "fig-import needs Node {MIN_NODE} or later, found {version}"
        ));
    }
    Ok(())
}

/// Parses the exporter's JSON lines.
///
/// # Arguments
/// * `text` - One `{ key, spec }` document per line.
///
/// # Returns
/// Each spec with its key.
///
/// # Errors
/// Returns an error for a line that is not JSON or has no key or spec.
pub fn parse(text: &str) -> XResult<Vec<(String, Spec)>> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let value: Value =
                serde_json::from_str(line).map_err(|error| format!("bad export line: {error}"))?;
            let key = value["key"]
                .as_str()
                .ok_or("an export line has no key")?
                .to_string();
            let spec = command(&value["spec"]).ok_or_else(|| format!("{key} has no spec"))?;
            Ok((key, spec))
        })
        .collect()
}

/// Reads an optional string field.
///
/// # Arguments
/// * `value` - The field.
///
/// # Returns
/// The string, or `None`.
fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_string)
}

/// Reads a list of strings.
///
/// # Arguments
/// * `value` - The field.
///
/// # Returns
/// The strings; anything else is skipped.
fn texts(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| items.iter().filter_map(text).collect())
        .unwrap_or_default()
}

/// Reads a boolean flag.
///
/// # Arguments
/// * `value` - The field.
///
/// # Returns
/// True only for `true`.
fn flag(value: &Value) -> bool {
    value.as_bool() == Some(true)
}

/// Reads a priority.
///
/// # Arguments
/// * `value` - The field.
///
/// # Returns
/// A value from 0 to 100, or `None`.
fn priority(value: &Value) -> Option<u8> {
    value
        .as_u64()
        .and_then(|value| u8::try_from(value).ok())
        .filter(|value| *value <= 100)
}

/// Reads template names.
///
/// # Arguments
/// * `value` - The field.
///
/// # Returns
/// The templates.
fn templates(value: &Value) -> Templates {
    let names = texts(value);
    let has = |name: &str| names.iter().any(|item| item == name);
    Templates {
        files: has("filepaths"),
        folders: has("folders"),
        history: has("history"),
    }
}

/// Reads a list of objects with a converter.
///
/// # Arguments
/// * `value` - The field.
/// * `convert` - Turns one object into an item, or `None` to skip it.
///
/// # Returns
/// The items.
fn list<T>(value: &Value, convert: impl Fn(&Value) -> Option<T>) -> Vec<T> {
    value
        .as_array()
        .map(|items| items.iter().filter_map(convert).collect())
        .unwrap_or_default()
}

/// Converts a command or subcommand.
///
/// # Arguments
/// * `value` - The exported command.
///
/// # Returns
/// The spec, or `None` when it has no name.
fn command(value: &Value) -> Option<Spec> {
    let names = texts(&value["names"]);
    if names.is_empty() {
        return None;
    }
    Some(Spec {
        names,
        description: text(&value["description"]),
        subcommands: list(&value["subcommands"], command),
        options: list(&value["options"], option),
        args: list(&value["args"], argument),
        load: text(&value["load"]),
        hidden: flag(&value["hidden"]),
        posix_noncompliant: flag(&value["posix"]),
        options_first: flag(&value["options_first"]),
        priority: priority(&value["priority"]),
        insert: text(&value["insert"]),
        additional: list(&value["additional"], suggestion),
    })
}

/// Converts an option.
///
/// # Arguments
/// * `value` - The exported option.
///
/// # Returns
/// The option, or `None` when it has no name.
fn option(value: &Value) -> Option<Opt> {
    let names = texts(&value["names"]);
    if names.is_empty() {
        return None;
    }
    Some(Opt {
        names,
        description: text(&value["description"]),
        args: list(&value["args"], argument),
        persistent: flag(&value["persistent"]),
        repeatable: flag(&value["repeatable"]),
        required: flag(&value["required"]),
        hidden: flag(&value["hidden"]),
        separator: text(&value["separator"]),
        priority: priority(&value["priority"]),
        insert: text(&value["insert"]),
    })
}

/// Converts an argument.
///
/// # Arguments
/// * `value` - The exported argument.
///
/// # Returns
/// The argument.
fn argument(value: &Value) -> Option<Arg> {
    Some(Arg {
        name: text(&value["name"]),
        description: text(&value["description"]),
        optional: flag(&value["optional"]),
        variadic: flag(&value["variadic"]),
        command: flag(&value["command"]),
        options_break: value["breaks"].as_bool() != Some(false),
        load: text(&value["load"]),
        templates: templates(&value["templates"]),
        suggestions: list(&value["suggestions"], suggestion),
        generators: list(&value["generators"], generator),
    })
}

/// Converts a static suggestion.
///
/// # Arguments
/// * `value` - The exported suggestion.
///
/// # Returns
/// The suggestion, or `None` when it has no name.
fn suggestion(value: &Value) -> Option<Suggestion> {
    let names = texts(&value["names"]);
    if names.is_empty() {
        return None;
    }
    Some(Suggestion {
        names,
        description: text(&value["description"]),
        insert: text(&value["insert"]),
        priority: priority(&value["priority"]),
        hidden: flag(&value["hidden"]),
    })
}

/// Converts a generator's static parts.
///
/// # Arguments
/// * `value` - The exported generator.
///
/// # Returns
/// The generator.
fn generator(value: &Value) -> Option<Generator> {
    Some(Generator {
        script: texts(&value["script"]),
        split: text(&value["split"]),
        templates: templates(&value["templates"]),
        post: flag(&value["post"]),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::sync::Arc;
    use std::time::Instant;

    use rustle_editor::complete::{
        CommandEntry, Commands, FileEntry, Kind, Request, Sources, complete,
    };
    use rustle_editor::specs::SpecPack;
    use rustle_store::lzfse_decode;

    use super::*;

    #[test]
    fn export_lines_become_specs() {
        let line = r#"{"key":"tool","spec":{"names":["tool"],"description":"A tool","options":[{"names":["-o","--out"],"separator":"=","args":[{"name":"file","templates":["filepaths"]}],"persistent":true}],"args":[{"name":"cmd","command":true,"breaks":false,"suggestions":[{"names":["run"],"priority":80}],"generators":[{"script":["tool","list"],"split":"\n","templates":[],"post":true}]}],"subcommands":[{"names":["sub"],"hidden":true}]}}"#;
        let entries = parse(line).unwrap();
        let (key, spec) = &entries[0];
        assert_eq!(key, "tool");
        assert_eq!(spec.options[0].separator.as_deref(), Some("="));
        assert!(spec.options[0].args[0].templates.files);
        assert!(spec.args[0].command && !spec.args[0].options_break);
        assert_eq!(spec.args[0].suggestions[0].priority, Some(80));
        assert!(spec.args[0].generators[0].post);
        assert!(spec.subcommands[0].hidden);
        assert!(parse("{\"key\":\"x\"}").is_err());
    }

    struct PackSources {
        pack: SpecPack,
        commands: Commands,
    }

    impl Sources for PackSources {
        fn commands(&self) -> &Commands {
            &self.commands
        }

        fn spec(&self, key: &str) -> Option<Arc<Spec>> {
            self.pack.get(key)
        }

        fn describe(&self, name: &str) -> Option<String> {
            self.pack.describe(name).map(str::to_string)
        }

        fn files(&self, _folder: &Path) -> Vec<FileEntry> {
            Vec::new()
        }
    }

    fn sources() -> PackSources {
        let bytes = fs::read(workspace_root().join(SPECS_PATH)).unwrap();
        let pack = SpecPack::open(bytes, lzfse_decode).expect("the pack opens");
        let commands = Commands::from_entries(
            pack.names()
                .filter(|name| !name.contains('/'))
                .map(|name| CommandEntry {
                    name: name.to_string(),
                    kind: Kind::Command,
                    detail: None,
                })
                .collect(),
        );
        PackSources { pack, commands }
    }

    fn labels(sources: &PackSources, text: &str) -> Vec<String> {
        let request = Request {
            text,
            cursor: text.len(),
            cwd: Path::new("/"),
            home: Path::new("/"),
            comments: true,
        };
        complete(&request, sources)
            .unwrap()
            .items
            .into_iter()
            .map(|item| item.label)
            .collect()
    }

    #[test]
    fn real_specs_drive_the_completion_engine() {
        let sources = sources();
        let started = Instant::now();
        let checkout = labels(&sources, "git che");
        let first = started.elapsed();
        assert!(checkout.contains(&"checkout".to_string()), "{checkout:?}");
        assert!(
            checkout.contains(&"cherry-pick".to_string()),
            "{checkout:?}"
        );
        let started = Instant::now();
        for _ in 0..100 {
            labels(&sources, "git commit --am");
        }
        let warm = started.elapsed() / 100;
        println!("git: first {first:?}, warm {warm:?}");
        assert!(
            labels(&sources, "git commit --am")
                .iter()
                .any(|label| label.contains("--amend"))
        );
        assert!(
            labels(&sources, "docker run --r")
                .iter()
                .any(|label| label.contains("--rm"))
        );
        assert!(
            labels(&sources, "npm ins")
                .iter()
                .any(|label| label == "install")
        );
        assert!(
            labels(&sources, "cargo b")
                .iter()
                .any(|label| label == "build")
        );
        assert!(
            labels(&sources, "brew ins")
                .iter()
                .any(|label| label == "install")
        );
        assert!(
            labels(&sources, "sudo git pu")
                .iter()
                .any(|label| label == "push")
        );
        let gi = complete(
            &Request {
                text: "gi",
                cursor: 2,
                cwd: Path::new("/"),
                home: Path::new("/"),
                comments: true,
            },
            &sources,
        )
        .unwrap();
        assert!(
            gi.items
                .iter()
                .any(|item| item.label == "git" && item.detail.is_some())
        );
    }

    #[test]
    fn the_committed_pack_holds_the_common_commands() {
        let bytes = fs::read(workspace_root().join(SPECS_PATH)).unwrap();
        let pack = SpecPack::open(bytes, lzfse_decode).expect("the pack opens");
        for name in [
            "git", "docker", "npm", "cargo", "brew", "kubectl", "ls", "ssh",
        ] {
            assert!(pack.get(name).is_some(), "{name} is missing");
        }
        assert!(!pack.contains("aws") && !pack.contains("gcloud") && !pack.contains("az"));
        let git = pack.get("git").unwrap();
        let checkout = git.subcommand("checkout").unwrap();
        assert!(!checkout.args.is_empty());
        assert!(
            git.subcommand("commit")
                .unwrap()
                .options
                .iter()
                .any(|option| option.names.iter().any(|name| name == "--message"))
        );
    }
}
