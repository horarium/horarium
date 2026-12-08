//! Loads every profile in `catalog/`, validates it against the schema and runs
//! its examples. CI runs this as its own step; the library itself does no I/O.

use std::fs;
use std::path::Path;

use horarium_catalog::{Catalog, Kind, Source};

fn read(kind: Kind, directory: &str) -> Vec<(Kind, String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files: Vec<_> = fs::read_dir(root.join(directory))
        .expect("catalog directory exists")
        .map(|entry| entry.expect("directory entry is readable").path())
        // Hidden files such as `.DS_Store` are not profiles.
        .filter(|file| {
            !file
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with('.'))
        })
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|file| {
            let name = file.file_name().expect("file has a name").to_string_lossy();
            let path = format!("{directory}/{name}");
            // Anything else would be skipped silently by a `*.yaml` filter.
            assert!(
                file.extension().is_some_and(|e| e == "yaml"),
                "{path}: profiles are `.yaml` files"
            );
            let text = fs::read_to_string(&file).expect("profile is readable UTF-8");
            (kind, path, text)
        })
        .collect()
}

fn lines<T: ToString>(items: &[T]) -> String {
    items
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn every_profile_loads_and_passes_its_examples() {
    let mut files = read(Kind::App, "catalog/apps");
    files.extend(read(Kind::Site, "catalog/sites"));
    let sources: Vec<_> = files
        .iter()
        .map(|(kind, path, text)| Source {
            kind: *kind,
            path,
            text,
        })
        .collect();

    let catalog = Catalog::load(&sources).unwrap_or_else(|errors| panic!("\n{}\n", lines(&errors)));
    let schema: serde_json::Value =
        serde_json::from_str(include_str!("../../../catalog/schema.json")).expect("schema is JSON");
    let validator = jsonschema::validator_for(&schema).expect("schema is valid");
    for (_, path, text) in &files {
        let profile: serde_json::Value =
            serde_saphyr::from_str(text).unwrap_or_else(|error| panic!("{path}: {error}"));
        if let Err(error) = validator.validate(&profile) {
            panic!("{path}: {}: {error}", error.instance_path());
        }
    }
    assert!(!catalog.apps().is_empty() && !catalog.sites().is_empty());
    if let Err(failures) = catalog.run_examples() {
        panic!("\n{}\n", lines(&failures));
    }
}
