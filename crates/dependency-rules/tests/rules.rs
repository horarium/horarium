//! The repository obeys the dependency rules of `docs/architecture.md` §12, and
//! each rule fails on a temporary workspace that breaks it.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use horarium_dependency_rules::{check_desktop, check_workspace, metadata};
use serde_json::Value;

fn repository() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crate lives in <root>/crates/dependency-rules")
}

#[test]
fn the_repository_obeys_the_rules() {
    let workspace = metadata(&repository().join("Cargo.toml"), &["--all-features"]);
    assert_eq!(check_workspace(&workspace), Vec::<String>::new());

    let desktop = metadata(
        &repository().join("apps/desktop/src-tauri/Cargo.toml"),
        &["--no-deps"],
    );
    // Cargo prints paths with symlinks resolved, and `repository()` may not
    // be, so the desktop check takes the root Cargo printed. If the two outputs
    // disagree on it, the check could match no path and pass: fail instead.
    let root = Path::new(workspace["workspace_root"].as_str().expect("a root"));
    let desktop_root = desktop["workspace_root"].as_str().expect("a root");
    assert!(
        Path::new(desktop_root).starts_with(root),
        "{desktop_root} is not under {}",
        root.display()
    );
    assert_eq!(check_desktop(&desktop, root), Vec::<String>::new());
}

/// ADR-0017: `horarium mcp` serves the standard streams and opens no socket.
/// What could: `tokio` with `net`, and the HTTP stacks of the SDK's other
/// transports. None of them may be in the dependency subgraph of
/// `horarium-mcp`: the walk starts at that crate and follows its resolved
/// dependencies, so another member that legitimately needs the network (the
/// model download, the update check) does not fail this test. That is also why
/// no workspace-wide ban on these crates exists: AGENTS.md allows the network
/// for those two user-initiated cases.
///
/// The walk follows every edge, dev- and build-dependencies included, without
/// filtering by `dep_kinds`. That is on purpose and conservative: a test-only
/// crate that pulls a listener fails here even though it cannot reach
/// `horarium mcp`, and then gets checked by hand.
///
/// One limit: Cargo resolves features once per workspace, so the `tokio`
/// features read below are the union over all members, not those requested by
/// `horarium-mcp` alone. If another member turns on `tokio/net`, this test
/// fails and the cause has to be checked by hand (`cargo tree -p horarium-mcp
/// -e features -i tokio`).
#[test]
fn the_mcp_server_has_no_way_to_listen() {
    const LISTENERS: &[&str] = &[
        "axum",
        "h2",
        "hyper",
        "mio",
        "reqwest",
        "socket2",
        "tiny_http",
        "tower",
        "warp",
    ];
    let workspace = metadata(&repository().join("Cargo.toml"), &["--all-features"]);
    let names: std::collections::HashMap<&str, &str> = workspace["packages"]
        .as_array()
        .expect("packages")
        .iter()
        .map(|package| {
            (
                package["id"].as_str().expect("an id"),
                package["name"].as_str().expect("a name"),
            )
        })
        .collect();
    let nodes: std::collections::HashMap<&str, &Value> = workspace["resolve"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .map(|node| (node["id"].as_str().expect("an id"), node))
        .collect();
    let root = names
        .iter()
        .find_map(|(id, name)| (*name == "horarium-mcp").then_some(*id))
        .expect("the workspace has a `horarium-mcp` crate");

    let mut seen = std::collections::HashSet::from([root]);
    let mut pending = vec![root];
    while let Some(id) = pending.pop() {
        let node = nodes[id];
        let name = names[id];
        assert!(
            !LISTENERS.contains(&name),
            "`{name}` is in the dependency graph of `horarium-mcp`; ADR-0017 says it opens no socket"
        );
        if name == "tokio" {
            let features: Vec<&str> = node["features"]
                .as_array()
                .expect("features")
                .iter()
                .filter_map(Value::as_str)
                .collect();
            assert!(
                !features.contains(&"net"),
                "`tokio` has its `net` feature on: {features:?}"
            );
        }
        for dependency in node["dependencies"].as_array().expect("dependencies") {
            let dependency = dependency.as_str().expect("an id");
            if seen.insert(dependency) {
                pending.push(dependency);
            }
        }
    }
    assert!(
        seen.len() > 1,
        "the walk found no dependency of `horarium-mcp`"
    );
}

/// A temporary repository made of path crates only, so Cargo needs no network.
struct Fixture {
    base: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        if base.exists() {
            fs::remove_dir_all(&base).expect("old fixture is removed");
        }
        fs::create_dir_all(base.join("repo")).expect("fixture directory");
        fs::write(
            base.join("repo/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n",
        )
        .expect("workspace manifest");
        Self { base }
    }

    fn package(&self, dir: &str, name: &str, rest: &str) {
        let dir = self.base.join(dir);
        fs::create_dir_all(dir.join("src")).expect("package directory");
        fs::write(dir.join("src/lib.rs"), "").expect("library");
        let mut manifest = format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\n");
        write!(manifest, "edition = \"2024\"\n{rest}").expect("manifest");
        fs::write(dir.join("Cargo.toml"), manifest).expect("package manifest");
    }

    /// A member of the workspace, in `crates/<dir>`.
    fn member(&self, dir: &str, dependencies: &str) {
        self.package(
            &format!("repo/crates/{dir}"),
            &format!("horarium-{dir}"),
            dependencies,
        );
    }

    /// A package that stands for one from a registry.
    fn external(&self, name: &str, rest: &str) {
        self.package(&format!("registry/{name}"), name, rest);
    }

    /// Writes the lockfile, then reads the graph the way the real check does.
    fn metadata(&self, manifest: &str, extra: &[&str]) -> Value {
        let manifest = self.base.join(manifest);
        let status = Command::new(env!("CARGO"))
            .args(["generate-lockfile", "--offline", "--manifest-path"])
            .arg(&manifest)
            .status()
            .expect("cargo runs");
        assert!(status.success(), "the fixture lockfile is written");
        metadata(&manifest, &[extra, &["--offline"]].concat())
    }

    fn check(&self) -> Vec<String> {
        check_workspace(&self.metadata("repo/Cargo.toml", &["--all-features"]))
    }
}

/// `table` with one dependency on a workspace member or an external package.
fn on_member(table: &str, dir: &str) -> String {
    format!("[{table}]\nhorarium-{dir} = {{ path = \"../{dir}\" }}\n")
}

fn on_external(table: &str, name: &str) -> String {
    format!("[{table}]\n{name} = {{ path = \"../../../registry/{name}\" }}\n")
}

#[track_caller]
fn assert_broken(broken: &[String], krate: &str, dependency: &str) {
    let start = format!("`{krate}` must not depend on `{dependency}`: ");
    assert!(
        broken
            .iter()
            .any(|message| message.starts_with(&start) && message.contains("§12")),
        "no message starts with {start:?} and names §12: {broken:#?}"
    );
}

#[test]
fn model_depends_on_no_workspace_crate() {
    for table in ["dependencies", "build-dependencies", "dev-dependencies"] {
        let fixture = Fixture::new(&format!("model-{table}"));
        fixture.member("model", &on_member(table, "other"));
        fixture.member("other", "");
        let broken = fixture.check();
        assert_broken(&broken, "horarium-model", "horarium-other");
        assert_eq!(broken.len(), 1, "{broken:#?}");
    }
}

#[test]
fn only_commands_depends_on_store() {
    for table in ["dependencies", "build-dependencies", "dev-dependencies"] {
        let fixture = Fixture::new(&format!("store-{table}"));
        fixture.member("store", "");
        fixture.member("commands", &on_member("dependencies", "store"));
        fixture.member("cli", &on_member("dependencies", "commands"));
        fixture.member("reports", &on_member(table, "store"));
        let broken = fixture.check();
        assert_broken(&broken, "horarium-reports", "horarium-store");
        assert_eq!(broken.len(), 1, "{broken:#?}");
    }
}

#[test]
fn nothing_depends_on_store_without_commands() {
    let fixture = Fixture::new("store-without-commands");
    fixture.member("store", "");
    fixture.member("cli", &on_member("dependencies", "store"));
    assert_broken(&fixture.check(), "horarium-cli", "horarium-store");
}

#[test]
fn the_desktop_app_does_not_depend_on_store() {
    let fixture = Fixture::new("store-desktop");
    fixture.member("store", "");
    fixture.package(
        "repo/apps/desktop",
        "horarium-desktop",
        "[dependencies]\nhorarium-store = { path = \"../../crates/store\" }\n[workspace]\n",
    );
    let desktop = fixture.metadata("repo/apps/desktop/Cargo.toml", &["--no-deps"]);
    // Cargo prints paths with symlinks resolved, so take the root from it.
    let root = Path::new(desktop["workspace_root"].as_str().expect("a root"));
    let repository = root.ancestors().nth(2).expect("<repo>/apps/desktop");
    assert_broken(
        &check_desktop(&desktop, repository),
        "horarium-desktop",
        "horarium-store",
    );
}

#[test]
fn a_pure_crate_does_not_reach_io() {
    for pure in ["model", "rules", "activities", "catalog"] {
        let fixture = Fixture::new(&format!("pure-{pure}"));
        fixture.external("rusqlite", "");
        fixture.external(
            "helper",
            "[dependencies]\nrusqlite = { path = \"../rusqlite\" }\n",
        );
        fixture.member(pure, &on_external("dependencies", "helper"));
        let broken = fixture.check();
        assert_broken(&broken, &format!("horarium-{pure}"), "rusqlite");
        assert!(broken[0].contains("-> helper -> rusqlite"), "{broken:#?}");
    }
}

#[test]
fn a_pure_crate_does_not_reach_store_or_the_collector() {
    let fixture = Fixture::new("pure-workspace");
    fixture.member("store", "");
    fixture.member("collector-macos", "");
    fixture.member("commands", &on_member("dependencies", "store"));
    fixture.member("suggest", &on_member("dependencies", "collector-macos"));
    // Both are reached through another crate: a direct edge to `store` would
    // already break the `commands` rule.
    fixture.member(
        "rules",
        &format!(
            "{}{}",
            on_member("dependencies", "commands"),
            on_member("dev-dependencies", "suggest")
        ),
    );
    let broken = fixture.check();
    assert_broken(&broken, "horarium-rules", "horarium-store");
    assert_broken(&broken, "horarium-rules", "horarium-collector-macos");
    assert_eq!(broken.len(), 2, "{broken:#?}");
}

#[test]
fn tokio_is_io_only_with_net_or_fs() {
    for (feature, io) in [("rt", false), ("net", true), ("fs", true)] {
        let fixture = Fixture::new(&format!("tokio-{feature}"));
        fixture.external("tokio", "[features]\nrt = []\nnet = []\nfs = []\n");
        fixture.member(
            "rules",
            &format!(
                "[dependencies]\ntokio = {{ path = \"../../../registry/tokio\", features = [\"{feature}\"] }}\n"
            ),
        );
        let broken = fixture.check();
        if io {
            assert_broken(&broken, "horarium-rules", "tokio");
            let named = format!("`tokio` with `{feature}`, features unified");
            assert!(broken[0].contains(&named), "{broken:#?}");
        } else {
            assert_eq!(broken, Vec::<String>::new());
        }
    }
}

/// The platform rule is transitive: a platform-named package reached only
/// through other third-party packages is reported, with the full chain.
#[test]
fn a_platform_crate_behind_third_party_crates_is_reported_with_its_chain() {
    let fixture = Fixture::new("platform-transitive");
    fixture.external("cocoa", "");
    fixture.external(
        "outer-helper",
        "[dependencies]\ninner-helper = { path = \"../inner-helper\" }\n",
    );
    fixture.external(
        "inner-helper",
        "[target.'cfg(target_os = \"macos\")'.dependencies]\ncocoa = { path = \"../cocoa\" }\n",
    );
    fixture.member("reports", &on_external("dependencies", "outer-helper"));
    let broken = fixture.check();
    assert_broken(&broken, "horarium-reports", "cocoa");
    assert_eq!(broken.len(), 1, "{broken:#?}");
    assert!(
        broken[0].contains("via horarium-reports -> outer-helper -> inner-helper -> cocoa"),
        "{broken:#?}"
    );
}

#[test]
fn platform_crates_stay_in_the_collector() {
    let names = [
        "objc2-app-kit",
        "core-foundation-sys",
        "core-graphics",
        "cocoa",
        "accessibility-sys",
        "io-kit-sys",
        "objc",
        "tauri",
        "security-framework",
        "dispatch2",
        "metal",
    ];
    for name in names {
        let fixture = Fixture::new(&format!("platform-{name}"));
        fixture.external(name, "");
        // The target-specific table counts on every host.
        let table = "target.'cfg(target_os = \"macos\")'.dependencies";
        fixture.member("collector-macos", &on_external(table, name));
        fixture.member("reports", &on_external(table, name));
        // Using the collector does not count as using the platform.
        fixture.member("cli", &on_member("dependencies", "collector-macos"));
        let broken = fixture.check();
        assert_broken(&broken, "horarium-reports", name);
        assert_eq!(broken.len(), 1, "{broken:#?}");
    }
}
