const FIELD: char = '\u{1f}';
const RECORD: char = '\u{1e}';

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShellMetadata {
    pub aliases: Vec<(String, String)>,
    pub functions: Vec<String>,
    pub builtins: Vec<String>,
    pub reserved: Vec<String>,
    pub suffix_aliases: Vec<String>,
    pub options: Vec<String>,
    pub path: String,
    pub history_file: String,
}

impl ShellMetadata {
    /// Parses the metadata records the integration sends when names or `PATH` change.
    ///
    /// # Arguments
    /// * `payload` - The decoded payload of a metadata marker.
    ///
    /// # Returns
    /// Sorted, de-duplicated names; unknown records are skipped.
    pub fn parse(payload: &[u8]) -> Self {
        let text = String::from_utf8_lossy(payload);
        let mut metadata = Self::default();
        for record in text.split(RECORD) {
            let mut fields = record.splitn(3, FIELD);
            let (Some(kind), Some(name)) = (fields.next(), fields.next()) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            let name = name.to_string();
            match kind {
                "a" => {
                    let value = fields.next().unwrap_or_default().to_string();
                    metadata.aliases.push((name, value));
                }
                "f" => metadata.functions.push(name),
                "b" => metadata.builtins.push(name),
                "r" => metadata.reserved.push(name),
                "s" => metadata.suffix_aliases.push(name),
                "o" => metadata.options.push(name),
                "p" => metadata.path = name,
                "h" => metadata.history_file = name,
                _ => {}
            }
        }
        metadata.aliases.sort();
        metadata.aliases.dedup_by(|a, b| a.0 == b.0);
        for names in [
            &mut metadata.functions,
            &mut metadata.builtins,
            &mut metadata.reserved,
            &mut metadata.suffix_aliases,
            &mut metadata.options,
        ] {
            names.sort();
            names.dedup();
        }
        metadata
    }

    /// Tells whether the shell reported an option as set.
    ///
    /// # Arguments
    /// * `name` - The option, as the integration names it (`comments`, `autocd`).
    ///
    /// # Returns
    /// True when it is set.
    pub fn option(&self, name: &str) -> bool {
        self.options.iter().any(|option| option == name)
    }

    /// Tells whether a word names an alias, function, builtin or reserved word.
    ///
    /// # Arguments
    /// * `word` - The command word.
    ///
    /// # Returns
    /// True when the shell defines it without looking at `PATH`.
    pub fn defines(&self, word: &str) -> bool {
        self.aliases
            .binary_search_by(|(name, _)| name.as_str().cmp(word))
            .is_ok()
            || [&self.functions, &self.builtins, &self.reserved]
                .iter()
                .any(|names| {
                    names
                        .binary_search_by(|name| name.as_str().cmp(word))
                        .is_ok()
                })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_record_kind() {
        let payload = "a\u{1f}ll\u{1f}ls -l\u{1e}f\u{1f}mkcd\u{1e}b\u{1f}cd\u{1e}r\u{1f}if\u{1e}\
                       p\u{1f}/usr/bin:/bin\u{1e}a\u{1f}gs\u{1f}git status\u{1e}\
                       s\u{1f}md\u{1e}o\u{1f}autocd\u{1e}h\u{1f}/h/.zsh_history\u{1e}";
        let metadata = ShellMetadata::parse(payload.as_bytes());
        assert_eq!(
            metadata.aliases,
            vec![
                ("gs".to_string(), "git status".to_string()),
                ("ll".to_string(), "ls -l".to_string()),
            ]
        );
        assert_eq!(metadata.functions, vec!["mkcd"]);
        assert_eq!(metadata.builtins, vec!["cd"]);
        assert_eq!(metadata.reserved, vec!["if"]);
        assert_eq!(metadata.path, "/usr/bin:/bin");
        assert_eq!(metadata.suffix_aliases, vec!["md"]);
        assert_eq!(metadata.history_file, "/h/.zsh_history");
        assert!(metadata.option("autocd") && !metadata.option("comments"));
        assert!(metadata.defines("ll") && metadata.defines("if") && metadata.defines("mkcd"));
        assert!(!metadata.defines("ls"));
    }

    #[test]
    fn alias_values_may_hold_separators_of_other_kinds() {
        let payload = "a\u{1f}x\u{1f}echo a=b \u{1f}c\u{1e}junk\u{1e}\u{1e}z\u{1f}q\u{1e}";
        let metadata = ShellMetadata::parse(payload.as_bytes());
        assert_eq!(
            metadata.aliases,
            vec![("x".to_string(), "echo a=b \u{1f}c".to_string())]
        );
        assert!(metadata.functions.is_empty());
    }
}
