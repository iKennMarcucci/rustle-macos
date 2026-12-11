use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::util::{XResult, cargo, output, workspace_root};

const DOMAIN: &[(&str, &[&str])] = &[
    ("rustle-core", &[]),
    ("rustle-term", &["rustle-core"]),
    ("rustle-shell", &["rustle-core"]),
    ("rustle-editor", &["rustle-core", "rustle-shell"]),
    ("rustle-session", &["rustle-core", "rustle-term"]),
    (
        "rustle-jobs",
        &["rustle-core", "rustle-term", "rustle-session"],
    ),
    ("rustle-remote", &["rustle-core"]),
    ("rustle-alias", &["rustle-core", "rustle-shell"]),
    ("rustle-update", &["rustle-core"]),
];
const ADAPTERS: &[&str] = &["rustle-pty", "rustle-store", "rustle-macos"];
const UI: &str = "rustle-ui";
const APP: &str = "rustle";
const PLATFORM_PREFIXES: &[&str] = &[
    "gpui",
    "objc",
    "cocoa",
    "core-foundation",
    "core-graphics",
    "core-text",
    "security-framework",
    "metal",
    "rusqlite",
    "libsqlite3-sys",
];

struct Graph {
    names: BTreeMap<String, String>,
    edges: BTreeMap<String, Vec<String>>,
    members: BTreeMap<String, String>,
}

impl Graph {
    /// Builds the dependency graph from `cargo metadata` output.
    ///
    /// # Arguments
    /// * `metadata` - Parsed JSON produced by `cargo metadata --format-version 1`.
    ///
    /// # Errors
    /// Returns an error when the expected JSON fields are missing.
    fn from_metadata(metadata: &Value) -> XResult<Self> {
        let names: BTreeMap<String, String> = metadata["packages"]
            .as_array()
            .ok_or("metadata has no packages")?
            .iter()
            .filter_map(|package| {
                Some((
                    package["id"].as_str()?.to_string(),
                    package["name"].as_str()?.to_string(),
                ))
            })
            .collect();
        let members = metadata["workspace_members"]
            .as_array()
            .ok_or("metadata has no workspace members")?
            .iter()
            .filter_map(|id| {
                let id = id.as_str()?;
                Some((names.get(id)?.clone(), id.to_string()))
            })
            .collect();
        let edges = metadata["resolve"]["nodes"]
            .as_array()
            .ok_or("metadata has no resolve graph")?
            .iter()
            .filter_map(|node| Some((node["id"].as_str()?.to_string(), runtime_deps(node))))
            .collect();
        Ok(Self {
            names,
            edges,
            members,
        })
    }

    /// Returns the workspace crates that a member depends on directly.
    ///
    /// # Arguments
    /// * `member` - Name of the workspace crate.
    ///
    /// # Returns
    /// Names of the workspace crates in its direct non-dev dependencies.
    fn direct_members(&self, member: &str) -> BTreeSet<String> {
        let Some(id) = self.members.get(member) else {
            return BTreeSet::new();
        };
        self.edges
            .get(id)
            .into_iter()
            .flatten()
            .filter_map(|dep| self.names.get(dep))
            .filter(|name| self.members.contains_key(*name))
            .cloned()
            .collect()
    }

    /// Returns the names of every package transitively reachable from a member.
    ///
    /// # Arguments
    /// * `member` - Name of the workspace crate.
    ///
    /// # Returns
    /// Names of all non-dev transitive dependencies.
    fn closure(&self, member: &str) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut stack: Vec<String> = self.members.get(member).cloned().into_iter().collect();
        while let Some(id) = stack.pop() {
            for dep in self.edges.get(&id).into_iter().flatten() {
                if seen.insert(dep.clone()) {
                    if let Some(name) = self.names.get(dep) {
                        names.insert(name.clone());
                    }
                    stack.push(dep.clone());
                }
            }
        }
        names
    }
}

/// Verifies that workspace crates respect the hexagonal dependency rules.
///
/// # Errors
/// Returns an error listing every violated rule.
pub fn check() -> XResult<()> {
    let raw = output(
        cargo()
            .current_dir(workspace_root())
            .args(["metadata", "--format-version", "1"])
            .args(["--filter-platform", "aarch64-apple-darwin"]),
    )?;
    let metadata: Value =
        serde_json::from_str(&raw).map_err(|error| format!("invalid metadata: {error}"))?;
    let graph = Graph::from_metadata(&metadata)?;
    let mut violations = Vec::new();
    for (name, allowed) in DOMAIN {
        check_domain(&graph, name, allowed, &mut violations);
    }
    for name in ADAPTERS {
        check_adapter(&graph, name, &mut violations);
    }
    check_ui(&graph, &mut violations);
    if violations.is_empty() {
        println!("dependency rules: ok");
        return Ok(());
    }
    for violation in &violations {
        eprintln!("  {violation}");
    }
    Err(format!("{} dependency rule violation(s)", violations.len()))
}

/// Checks that a domain crate only uses allowed workspace crates and no platform crates.
///
/// # Arguments
/// * `graph` - The workspace dependency graph.
/// * `name` - The domain crate to check.
/// * `allowed` - Workspace crates it may depend on directly.
/// * `violations` - Collector for rule violations.
fn check_domain(graph: &Graph, name: &str, allowed: &[&str], violations: &mut Vec<String>) {
    if !graph.members.contains_key(name) {
        violations.push(format!("{name}: domain crate missing from workspace"));
        return;
    }
    for dep in graph.direct_members(name) {
        if !allowed.contains(&dep.as_str()) {
            violations.push(format!("{name}: domain crate must not depend on {dep}"));
        }
    }
    for dep in graph.closure(name) {
        if is_platform(&dep) {
            violations.push(format!("{name}: domain crate pulls platform crate {dep}"));
        }
    }
}

/// Checks that an adapter depends on neither GPUI, the UI, the app nor other adapters.
///
/// # Arguments
/// * `graph` - The workspace dependency graph.
/// * `name` - The adapter crate to check.
/// * `violations` - Collector for rule violations.
fn check_adapter(graph: &Graph, name: &str, violations: &mut Vec<String>) {
    for dep in graph.direct_members(name) {
        if ADAPTERS.contains(&dep.as_str()) || dep == UI || dep == APP {
            violations.push(format!("{name}: adapter must not depend on {dep}"));
        }
    }
    for dep in graph.closure(name) {
        if dep.starts_with("gpui") {
            violations.push(format!("{name}: adapter must not pull {dep}"));
        }
    }
}

/// Checks that the UI kit only depends on `rustle-core` within the workspace.
///
/// # Arguments
/// * `graph` - The workspace dependency graph.
/// * `violations` - Collector for rule violations.
fn check_ui(graph: &Graph, violations: &mut Vec<String>) {
    for dep in graph.direct_members(UI) {
        if dep != "rustle-core" {
            violations.push(format!("{UI}: UI kit must not depend on {dep}"));
        }
    }
}

/// Tells whether a package name belongs to a platform or UI framework crate.
///
/// # Arguments
/// * `name` - The package name.
///
/// # Returns
/// True when the name starts with a forbidden platform prefix.
fn is_platform(name: &str) -> bool {
    PLATFORM_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// Returns the ids of the non-dev dependencies of a resolve node.
///
/// # Arguments
/// * `node` - A node of `resolve.nodes`.
///
/// # Returns
/// Package ids reachable through normal or build dependencies.
fn runtime_deps(node: &Value) -> Vec<String> {
    node["deps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|dep| {
            dep["dep_kinds"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|kind| kind["kind"].as_str() != Some("dev"))
        })
        .filter_map(|dep| dep["pkg"].as_str().map(String::from))
        .collect()
}
