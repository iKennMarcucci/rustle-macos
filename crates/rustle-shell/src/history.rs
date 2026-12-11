use crate::{Dialect, ShellKind, ShellMetadata, analyze};

const META: u8 = 0x83;
const META_MASK: u8 = 0x20;
const JOIN_LIMIT: usize = 32;
const BASH_GROUP_START: &str = "{ ";
const BASH_GROUP_ENDS: [&str; 2] = ["\n}", "; }"];

/// Reads the commands saved in a shell's history file, oldest first.
///
/// # Arguments
/// * `kind` - The shell that wrote the file.
/// * `bytes` - The file contents, or its tail starting on an entry boundary.
///
/// # Returns
/// The commands, without timestamps or blank entries.
pub fn parse_history(kind: ShellKind, bytes: &[u8]) -> Vec<String> {
    let entries = match kind {
        ShellKind::Zsh => zsh_entries(&String::from_utf8_lossy(&unmetafy(bytes))),
        ShellKind::Bash => bash_entries(&String::from_utf8_lossy(bytes)),
        ShellKind::Other => Vec::new(),
    };
    entries
        .into_iter()
        .filter(|entry| !entry.trim().is_empty())
        .collect()
}

/// Undoes zsh's escaping of special bytes, which it writes as `0x83` followed by the byte XOR `0x20`.
///
/// # Arguments
/// * `bytes` - Metafied bytes.
///
/// # Returns
/// The plain bytes.
fn unmetafy(bytes: &[u8]) -> Vec<u8> {
    let mut plain = Vec::with_capacity(bytes.len());
    let mut iter = bytes.iter();
    while let Some(&byte) = iter.next() {
        if byte != META {
            plain.push(byte);
        } else if let Some(&next) = iter.next() {
            plain.push(next ^ META_MASK);
        }
    }
    plain
}

/// Splits a zsh history file into entries, joining lines that end in a backslash.
///
/// # Arguments
/// * `text` - The unmetafied file.
///
/// # Returns
/// The entries.
fn zsh_entries(text: &str) -> Vec<String> {
    let mut entries = Vec::new();
    let mut entry = String::new();
    for line in text.split_terminator('\n') {
        if let Some(head) = line.strip_suffix('\\') {
            entry.push_str(head);
            entry.push('\n');
            continue;
        }
        let trimmed = line.trim_end_matches(' ');
        let line = if trimmed.len() < line.len() && trimmed.ends_with('\\') {
            &line[..line.len() - 1]
        } else {
            line
        };
        entry.push_str(line);
        entries.push(zsh_command(&std::mem::take(&mut entry)));
    }
    if !entry.is_empty() {
        entries.push(zsh_command(entry.trim_end_matches('\n')));
    }
    entries
}

/// Drops the `: <start>:<elapsed>;` prefix of extended history, or the backslash before a leading colon.
///
/// # Arguments
/// * `entry` - The entry as saved.
///
/// # Returns
/// The command.
fn zsh_command(entry: &str) -> String {
    if let Some((stamp, command)) = entry
        .strip_prefix(": ")
        .and_then(|rest| rest.split_once(';'))
        && let Some((start, elapsed)) = stamp.split_once(':')
        && digits(start)
        && digits(elapsed)
    {
        return command.to_string();
    }
    entry
        .strip_prefix("\\:")
        .map_or_else(|| entry.to_string(), |rest| format!(":{rest}"))
}

/// Splits a bash history file into entries, skipping timestamps and rejoining commands split over lines.
///
/// # Arguments
/// * `text` - The file.
///
/// # Returns
/// The entries; a line that leaves a command open takes the next lines that close it, if any do.
fn bash_entries(text: &str) -> Vec<String> {
    let mut lines: Vec<(&str, bool)> = Vec::new();
    let mut stamped = false;
    for line in text.lines() {
        if line.strip_prefix('#').is_some_and(digits) {
            stamped = true;
            continue;
        }
        lines.push((line, stamped));
        stamped = false;
    }
    let mut entries = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let end = closing_line(&lines, index);
        let joined: Vec<&str> = lines[index..end].iter().map(|(line, _)| *line).collect();
        entries.push(bash_command(&joined.join("\n")));
        index = end;
    }
    entries
}

/// Finds where the bash command starting on a line ends.
///
/// # Arguments
/// * `lines` - The file's lines, each with whether a timestamp came right before it.
/// * `first` - The command's first line.
///
/// # Returns
/// The index after its last line; just the first line when nothing within reach closes it.
fn closing_line(lines: &[(&str, bool)], first: usize) -> usize {
    let dialect = Dialect::new(ShellKind::Bash, &ShellMetadata::default());
    let mut joined = String::new();
    for (end, (line, stamped)) in lines.iter().enumerate().skip(first).take(JOIN_LIMIT) {
        if end > first {
            if *stamped {
                break;
            }
            joined.push('\n');
        }
        joined.push_str(line);
        if analyze(&joined, dialect).complete {
            return end + 1;
        }
    }
    first + 1
}

/// Removes the `{ … }` group Rustle wraps multi-line bash submissions in, which bash may save as `{ …; }`.
///
/// # Arguments
/// * `entry` - The entry as saved.
///
/// # Returns
/// The command as typed.
fn bash_command(entry: &str) -> String {
    entry
        .strip_prefix(BASH_GROUP_START)
        .and_then(|rest| {
            BASH_GROUP_ENDS
                .iter()
                .find_map(|end| rest.strip_suffix(end))
        })
        .unwrap_or(entry)
        .to_string()
}

/// Tells whether text is a non-empty run of ASCII digits.
///
/// # Arguments
/// * `text` - The text.
///
/// # Returns
/// True for digits only.
fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zsh(bytes: &[u8]) -> Vec<String> {
        parse_history(ShellKind::Zsh, bytes)
    }

    fn bash(text: &str) -> Vec<String> {
        parse_history(ShellKind::Bash, text.as_bytes())
    }

    #[test]
    fn zsh_reads_plain_and_extended_entries() {
        let file = b": 1700000000:0;git status\n\
                     ls -la\n\
                     : 1700000001:3;for i in 1 2\\\ndo echo $i\\\ndone\n\
                     \\: not a stamp\n\
                     : 12:x;kept as typed\n\
                     echo end\\ \n\
                     echo spaced\\  \n\
                     \n";
        assert_eq!(
            zsh(file),
            vec![
                "git status",
                "ls -la",
                "for i in 1 2\ndo echo $i\ndone",
                ": not a stamp",
                ": 12:x;kept as typed",
                "echo end\\",
                "echo spaced\\ ",
            ]
        );
    }

    #[test]
    fn zsh_decodes_metafied_bytes_and_unfinished_entries() {
        let mut file = b": 1:0;echo ".to_vec();
        for byte in "ñ🦀".bytes() {
            if (0x83..=0xa2).contains(&byte) {
                file.extend([META, byte ^ META_MASK]);
            } else {
                file.push(byte);
            }
        }
        file.extend(b"\nprintf a\\\n");
        assert_eq!(zsh(&file), vec!["echo ñ🦀", "printf a"]);
        assert!(zsh(b"").is_empty());
    }

    #[test]
    fn bash_skips_timestamps_and_rejoins_open_commands() {
        let file = "#1700000000\n\
                    ls\n\
                    #1700000001\n\
                    { for i in 1 2\n\
                    do echo $i\n\
                    done\n\
                    }\n\
                    echo \"two\n\
                    lines\"\n\
                    #12 a comment\n\
                    { echo kept; } >/dev/null\n\
                    { for a in 1 2; do echo $a; done; }\n\
                    { cat <<'EOF'; }\n\
                    { echo \"three\n\
                    lines\"; }\n";
        assert_eq!(
            bash(file),
            vec![
                "ls",
                "for i in 1 2\ndo echo $i\ndone",
                "echo \"two\nlines\"",
                "#12 a comment",
                "{ echo kept; } >/dev/null",
                "for a in 1 2; do echo $a; done",
                "cat <<'EOF'",
                "echo \"three\nlines\"",
            ]
        );
    }

    #[test]
    fn bash_gives_up_joining_at_a_timestamp_or_the_limit() {
        assert_eq!(
            bash("echo \"open\n#1700000000\nls\n"),
            vec!["echo \"open", "ls"]
        );
        assert_eq!(
            bash("echo 'open\nls\necho 'x'\n"),
            vec!["echo 'open", "ls", "echo 'x'"]
        );
        let mut file = String::from("echo 'open\n");
        for index in 0..JOIN_LIMIT {
            file.push_str(&format!("cmd{index}\n"));
        }
        let entries = bash(&file);
        assert_eq!(entries.len(), JOIN_LIMIT + 1);
        assert_eq!(entries[0], "echo 'open");
        assert_eq!(entries[JOIN_LIMIT], format!("cmd{}", JOIN_LIMIT - 1));
        assert!(parse_history(ShellKind::Other, b"ls\n").is_empty());
    }
}
