//! The crate dependency rules of `docs/architecture.md` §12, checked on the
//! output of `cargo metadata`. Only the tests of this crate use it.
//!
//! A crate has a role when it lives in `crates/<role name>`, so a new crate
//! needs no change here unless it is pure, platform or `store`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::process::Command;

use serde_json::Value;

// The lists of §12. Names are directories under `crates/` or package names.
// `IO_CRATES` and `PLATFORM_PREFIXES` are best-effort denylists: when a pure
// crate, or a crate other than `collector-macos`, takes a dependency that does
// I/O or calls the platform and is not listed, add it here.

/// Crates that must reach no I/O crate. This checks dependencies only: a pure
/// crate that calls `std::fs` or `std::net` itself is not caught here.
const PURE: &[&str] = &["model", "rules", "activities", "catalog"];
const STORE: &str = "store";
/// The only crate that may depend on `store`.
const STORE_USER: &str = "commands";
/// The only crate under `crates/` with platform code.
const PLATFORM: &str = "collector-macos";
/// Packages that do I/O: a pure crate must not reach them.
const IO_CRATES: &[&str] = &[
    "attohttpc",
    "curl",
    "hyper",
    "isahc",
    "libsqlite3-sys",
    "mio",
    "nix",
    "notify",
    "reqwest",
    "rusqlite",
    "socket2",
    "sqlx",
    "tempfile",
    "ureq",
    "walkdir",
];
/// `tokio` does I/O only with these features.
const TOKIO_IO_FEATURES: &[&str] = &["fs", "net"];
/// Prefixes of package names that call the platform.
const PLATFORM_PREFIXES: &[&str] = &[
    "accessibility",
    "block2",
    "cocoa",
    "core-foundation",
    "core-graphics",
    "dispatch2",
    "io-kit",
    "metal",
    "objc",
    "security-framework",
    "tauri",
];

/// Runs `cargo metadata --locked` on a manifest. `extra` narrows or widens the
/// resolution, for example `--all-features`.
///
/// `--locked` on purpose: the repository commits a lockfile for the workspace
/// and one for `apps/desktop/src-tauri`, and CI builds both with `--locked`, so
/// a missing or stale lockfile is a failure there too.
///
/// # Panics
///
/// If Cargo fails or prints something that is not JSON.
#[must_use]
pub fn metadata(manifest: &Path, extra: &[&str]) -> Value {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args(["metadata", "--locked", "--format-version", "1"])
        .arg("--manifest-path")
        .arg(manifest)
        .args(extra)
        .output()
        .expect("cargo metadata runs");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("cargo metadata prints JSON")
}

struct Package<'a> {
    name: &'a str,
    /// The directory under `crates/`, for a package of this repository.
    crate_dir: Option<&'a str>,
    in_repository: bool,
}

struct Node<'a> {
    features: Vec<&'a str>,
    /// Dependency and whether only dev builds use the edge.
    deps: Vec<(&'a str, bool)>,
}

fn text(value: &Value) -> &str {
    value.as_str().expect("cargo metadata: a string")
}

fn list(value: &Value) -> &[Value] {
    value.as_array().expect("cargo metadata: an array")
}

/// The directory name of `path` if it is `<root>/crates/<name>`.
fn crate_dir<'a>(path: &'a Path, root: &Path) -> Option<&'a str> {
    let mut parts = path.strip_prefix(root).ok()?.iter();
    match (parts.next()?.to_str()?, parts.next()?.to_str()?) {
        ("crates", name) if parts.next().is_none() => Some(name),
        _ => None,
    }
}

/// Every broken rule in a resolved workspace graph (`cargo metadata` without
/// `--no-deps`), one message each.
///
/// Features are the ones unified over the whole workspace, so the `tokio` rule
/// can only report too much, never too little. Its message names the unified
/// features, so a crate flagged for another crate's `tokio` features shows it.
///
/// # Panics
///
/// If `metadata` does not have the shape of `cargo metadata` output.
#[must_use]
pub fn check_workspace(metadata: &Value) -> Vec<String> {
    let root = Path::new(text(&metadata["workspace_root"]));
    let packages: HashMap<&str, Package> = list(&metadata["packages"])
        .iter()
        .map(|package| {
            let dir = Path::new(text(&package["manifest_path"]))
                .parent()
                .expect("a manifest has a directory");
            let in_repository = package["source"].is_null() && dir.starts_with(root);
            let package_entry = Package {
                name: text(&package["name"]),
                crate_dir: crate_dir(dir, root).filter(|_| in_repository),
                in_repository,
            };
            (text(&package["id"]), package_entry)
        })
        .collect();
    let nodes: HashMap<&str, Node> = list(&metadata["resolve"]["nodes"])
        .iter()
        .map(|node| {
            let deps = list(&node["deps"])
                .iter()
                .map(|dep| {
                    let dev_only = list(&dep["dep_kinds"])
                        .iter()
                        .all(|kind| kind["kind"] == "dev");
                    (text(&dep["pkg"]), dev_only)
                })
                .collect();
            let features = list(&node["features"]).iter().map(text).collect();
            (text(&node["id"]), Node { features, deps })
        })
        .collect();

    let mut broken = Vec::new();
    for member in list(&metadata["workspace_members"]).iter().map(text) {
        check_member(member, &packages, &nodes, &mut broken);
    }
    broken.sort();
    broken
}

fn check_member(
    member: &str,
    packages: &HashMap<&str, Package>,
    nodes: &HashMap<&str, Node>,
    broken: &mut Vec<String>,
) {
    let own = &packages[member];
    let own_dir = own.crate_dir.unwrap_or_default();

    if own_dir != STORE_USER {
        for (dep, _) in &nodes[member].deps {
            if *dep != member && packages[dep].crate_dir == Some(STORE) {
                broken.push(format!(
                    "`{}` must not depend on `{}`: only `{STORE_USER}` accesses `{STORE}` (docs/architecture.md §12)",
                    own.name, packages[dep].name
                ));
            }
        }
    }

    // Breadth first, so every package is reported with its shortest chain.
    // Dev dependencies count for the member itself only: Cargo never builds the
    // dev dependencies of a dependency.
    let mut seen = HashSet::from([member]);
    let mut queue = VecDeque::from([(member, vec![own.name])]);
    while let Some((id, chain)) = queue.pop_front() {
        for &(dep, dev_only) in &nodes[id].deps {
            if (dev_only && id != member) || !seen.insert(dep) {
                continue;
            }
            let package = &packages[dep];
            let mut chain = chain.clone();
            chain.push(package.name);

            let mut report = |rule: &str| {
                broken.push(format!(
                    "`{}` must not depend on `{}`: {rule} (docs/architecture.md §12; via {})",
                    own.name,
                    package.name,
                    chain.join(" -> ")
                ));
            };
            if own_dir == "model" && package.in_repository {
                report("`model` depends on no workspace crate");
            } else if PURE.contains(&own_dir)
                && let Some(io) = does_io(package, &nodes[dep])
            {
                report(&format!("a pure crate reaches no I/O crate{io}"));
            }
            // What `collector-macos` itself pulls in is allowed to whoever
            // uses it, so the walk stops there.
            if package.crate_dir == Some(PLATFORM) {
                continue;
            }
            // Transitive on purpose: a platform-named package is reported
            // wherever the walk reaches it, third-party through third-party
            // included, and the message carries the chain. `metadata` runs
            // without `--filter-platform`, so target-specific dependencies of
            // every platform are in the graph and count.
            if own_dir != PLATFORM && calls_the_platform(package.name) {
                report("platform calls live only in `collector-macos` and `apps/desktop`");
            }
            queue.push_back((dep, chain));
        }
    }
}

/// `Some` when `package` does I/O, with what to add to the message: for
/// `tokio`, its I/O features as unified over the workspace.
fn does_io(package: &Package, node: &Node) -> Option<String> {
    if matches!(package.crate_dir, Some(STORE | PLATFORM)) || IO_CRATES.contains(&package.name) {
        return Some(String::new());
    }
    if package.name != "tokio" {
        return None;
    }
    let features: Vec<String> = node
        .features
        .iter()
        .filter(|feature| TOKIO_IO_FEATURES.contains(feature))
        .map(|feature| format!("`{feature}`"))
        .collect();
    (!features.is_empty()).then(|| {
        format!(
            " (`tokio` with {}, features unified over the workspace)",
            features.join(", ")
        )
    })
}

fn calls_the_platform(name: &str) -> bool {
    PLATFORM_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// The `store` rule for `apps/desktop`, a workspace of its own. It needs only
/// the declared dependencies (`cargo metadata --no-deps`), so Linux does not
/// have to resolve Tauri; the other rules do not restrict the desktop app.
///
/// # Panics
///
/// If `metadata` does not have the shape of `cargo metadata` output.
#[must_use]
pub fn check_desktop(metadata: &Value, repository: &Path) -> Vec<String> {
    let mut broken = Vec::new();
    for package in list(&metadata["packages"]) {
        for dep in list(&package["dependencies"]) {
            let path = dep["path"].as_str().map(Path::new);
            if path.and_then(|path| crate_dir(path, repository)) == Some(STORE) {
                broken.push(format!(
                    "`{}` must not depend on `{}`: only `{STORE_USER}` accesses `{STORE}` (docs/architecture.md §12)",
                    text(&package["name"]),
                    text(&dep["name"])
                ));
            }
        }
    }
    broken
}
