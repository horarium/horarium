//! Architecture §12: `model` depends on no other workspace crate.

use std::path::Path;
use std::process::Command;

/// Asks Cargo for everything `horarium-model` depends on, over all dependency
/// kinds (normal, build, dev), targets and features, and rejects any package
/// that lives inside this repository.
#[test]
fn model_depends_on_no_workspace_crate() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crate lives in <root>/crates/model");
    let output = Command::new(env!("CARGO"))
        .current_dir(root)
        .args(["tree", "--locked", "--package", env!("CARGO_PKG_NAME")])
        .args(["--edges", "normal,build,dev", "--target", "all"])
        .args(["--all-features", "--prefix", "none", "--format", "{p}"])
        .output()
        .expect("cargo tree runs");
    assert!(
        output.status.success(),
        "cargo tree failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let tree = String::from_utf8(output.stdout).expect("cargo tree prints UTF-8");
    // Path packages are printed as `name vX.Y.Z (/path/to/crate)`.
    let inside_repository = format!("({}/", root.display());
    let own_name = format!("{} ", env!("CARGO_PKG_NAME"));
    let mut lines = tree.lines().filter(|line| !line.is_empty());

    let first = lines.next().expect("cargo tree lists the package itself");
    assert!(
        first.starts_with(&own_name) && first.contains(&inside_repository),
        "unexpected `cargo tree` format, the rule cannot be checked: {first}"
    );

    let offenders: Vec<&str> = lines
        .filter(|line| line.contains(&inside_repository) && !line.starts_with(&own_name))
        .collect();
    assert!(
        offenders.is_empty(),
        "`model` must not depend on other workspace crates (docs/architecture.md §12): {offenders:?}"
    );
}
