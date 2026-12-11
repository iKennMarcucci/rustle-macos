#![allow(clippy::unwrap_used, clippy::expect_used)]

use rustle_editor::specs::{Arg, Generator, Opt, Spec, SpecPack, Suggestion, Templates, encode};
use std::cell::RefCell;

thread_local! {
    static STORED: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
}

fn compress(bytes: &[u8]) -> Option<Vec<u8>> {
    STORED.with_borrow_mut(|stored| {
        stored.push(bytes.to_vec());
        Some(
            u32::try_from(stored.len() - 1)
                .unwrap()
                .to_le_bytes()
                .to_vec(),
        )
    })
}

fn decompress(bytes: &[u8], raw: usize) -> Option<Vec<u8>> {
    let index = u32::from_le_bytes(bytes.try_into().ok()?);
    STORED.with_borrow(|stored| {
        stored
            .get(usize::try_from(index).ok()?)
            .filter(|data| data.len() == raw)
            .cloned()
    })
}

fn git() -> Spec {
    Spec {
        names: vec!["git".to_string()],
        description: Some("The stupid content tracker".to_string()),
        options: vec![Opt {
            names: vec!["-C".to_string()],
            description: Some("Run as if git was started in <path>".to_string()),
            args: vec![Arg {
                name: Some("path".to_string()),
                templates: Templates {
                    folders: true,
                    ..Templates::default()
                },
                ..Arg::default()
            }],
            persistent: true,
            ..Opt::default()
        }],
        subcommands: vec![Spec {
            names: vec!["checkout".to_string(), "co".to_string()],
            description: Some("Switch branches".to_string()),
            args: vec![Arg {
                name: Some("branch".to_string()),
                optional: true,
                generators: vec![Generator {
                    script: vec!["git".to_string(), "branch".to_string()],
                    split: Some("\n".to_string()),
                    templates: Templates::default(),
                    post: true,
                }],
                suggestions: vec![Suggestion {
                    names: vec!["-".to_string()],
                    description: Some("Previous branch".to_string()),
                    priority: Some(90),
                    ..Suggestion::default()
                }],
                ..Arg::default()
            }],
            options: vec![Opt {
                names: vec!["-b".to_string()],
                separator: Some("=".to_string()),
                args: vec![Arg::default()],
                ..Opt::default()
            }],
            priority: Some(70),
            ..Spec::default()
        }],
        additional: vec![Suggestion {
            names: vec!["commit -m 'msg'".to_string()],
            insert: Some("commit -m '{cursor}'".to_string()),
            ..Suggestion::default()
        }],
        ..Spec::default()
    }
}

fn pack(compressed: bool) -> Vec<u8> {
    let entries = vec![
        ("git".to_string(), git()),
        (
            "python".to_string(),
            Spec {
                names: vec!["python".to_string(), "python3".to_string()],
                ..Spec::default()
            },
        ),
        (
            "dotnet/dotnet-build".to_string(),
            Spec {
                names: vec!["build".to_string()],
                posix_noncompliant: true,
                options_first: true,
                hidden: true,
                ..Spec::default()
            },
        ),
    ];
    if compressed {
        encode(&entries, compress)
    } else {
        encode(&entries, |_| None)
    }
}

#[test]
fn a_pack_round_trips_every_field_and_indexes_aliases() {
    for compressed in [false, true] {
        let pack = SpecPack::open(pack(compressed), decompress).expect("pack opens");
        assert_eq!(
            pack.names().collect::<Vec<_>>(),
            ["build", "dotnet/dotnet-build", "git", "python", "python3"]
        );
        assert_eq!(*pack.get("git").unwrap(), git());
        let checkout = pack.get("git").unwrap();
        let checkout = checkout.subcommand("co").unwrap();
        assert_eq!(checkout.names[0], "checkout");
        assert!(same_spec(&pack, "python", "python3"));
        assert!(pack.get("dotnet/dotnet-build").unwrap().posix_noncompliant);
        assert!(pack.get("build").unwrap().hidden);
        assert!(pack.get("ruby").is_none());
        assert!(pack.contains("git") && !pack.contains("gi"));
        assert_eq!(pack.describe("git"), Some("The stupid content tracker"));
        assert_eq!(pack.describe("python3"), None);
    }
}

fn same_spec(pack: &SpecPack, left: &str, right: &str) -> bool {
    std::sync::Arc::ptr_eq(&pack.get(left).unwrap(), &pack.get(right).unwrap())
}

#[test]
fn damaged_packs_are_refused_without_panicking() {
    for compressed in [false, true] {
        let bytes = pack(compressed);
        for len in 0..bytes.len() {
            assert!(SpecPack::open(bytes[..len].to_vec(), decompress).is_none());
        }
        for index in 0..bytes.len() {
            let mut damaged = bytes.clone();
            damaged[index] ^= 0x5A;
            if let Some(pack) = SpecPack::open(damaged, decompress) {
                for name in pack.names().map(str::to_string).collect::<Vec<_>>() {
                    let _ = pack.get(&name);
                }
            }
        }
    }
}
