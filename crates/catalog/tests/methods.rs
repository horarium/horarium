//! The `method` slot of an app profile (ADR-0019).

use std::fs;
use std::path::Path;

use horarium_catalog::{Catalog, Kind, Method, Source, built_in_methods};

const PASEO: &str = include_str!("../../../catalog/apps/paseo.yaml");

fn load(text: &str) -> Result<Catalog, String> {
    let source = Source {
        kind: Kind::App,
        path: "p.yaml",
        text,
    };
    Catalog::load(&[source]).map_err(|errors| {
        errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn paseo() -> Catalog {
    load(PASEO).expect("paseo loads")
}

#[test]
fn the_method_value_becomes_a_field_and_fills_the_entity() {
    let catalog = paseo();
    let profile = catalog.app("sh.paseo.desktop", "").expect("profile");
    assert_eq!(
        profile.method(),
        Some(&Method::AxField {
            field: "project".to_owned(),
            ancestor_levels: 16,
            band: 64,
            max_gap: 16,
        })
    );
    let found = profile.extract_with("harbor refactor", Some("tidepool"));
    assert_eq!(found.fields["project"], "tidepool");
    assert_eq!(found.fields["session"], "harbor refactor");
    assert_eq!(
        found.entity.expect("entity").id,
        "tidepool / harbor refactor"
    );
}

#[test]
fn without_the_value_there_is_a_session_and_no_entity() {
    let catalog = paseo();
    let profile = catalog.app("sh.paseo.desktop", "").expect("profile");
    for value in [None, Some("")] {
        let found = profile.extract_with("harbor refactor", value);
        assert_eq!(found.fields.len(), 1);
        assert_eq!(found.fields["session"], "harbor refactor");
        assert!(found.entity.is_none());
    }
}

#[test]
fn a_title_no_pattern_matches_takes_nothing_from_the_value() {
    let catalog = paseo();
    let profile = catalog.app("sh.paseo.desktop", "").expect("profile");
    let found = profile.extract_with("Paseo", Some("tidepool"));
    assert!(!found.matched && found.fields.is_empty() && found.entity.is_none());
}

#[test]
fn a_profile_without_a_method_ignores_the_value() {
    let text = "id: a\nbundle_ids: [a]\ncategory: x\ntitle: { patterns: ['^(?P<s>.+)$'] }\nexamples: [{title: t, expect: {s: t}}]\n";
    let catalog = load(text).expect("loads");
    let found = catalog
        .app("a", "")
        .expect("a")
        .extract_with("t", Some("v"));
    assert_eq!(found.fields.len(), 1);
}

#[test]
fn the_loader_rejects_what_the_method_cannot_do() {
    let wrong = |from: &str, to: &str| {
        assert!(PASEO.contains(from), "{from}");
        load(&PASEO.replacen(from, to, 1)).expect_err(to)
    };
    // The template needs a field nobody supplies.
    let message = wrong(
        "method: { name: ax_field, field: project, ancestor_levels: '16', band: '64', max_gap: '16' }\n",
        "",
    );
    assert!(
        message.contains("no pattern captures `project`"),
        "{message}"
    );
    // A pattern group of the same name would be silently replaced.
    let message = wrong("'^(?P<session>.+)$'", "'^(?P<session>.+)(?P<project>x)?$'");
    assert!(message.contains("also a group of a pattern"), "{message}");
    let message = wrong("name: ax_field", "name: scan");
    assert!(message.contains("unknown method"), "{message}");
    let message = wrong("ancestor_levels: '16'", "ancestor_levels: '40'");
    assert!(message.contains("from 1 to 32"), "{message}");
    for levels in ["'016'", "'+16'", "' 16'", "''"] {
        let message = wrong(
            "ancestor_levels: '16'",
            &format!("ancestor_levels: {levels}"),
        );
        assert!(message.contains("from 1 to 32"), "{levels}: {message}");
    }
    for band in ["'0'", "'1001'", "'064'", "'+64'", "'1.5'"] {
        let message = wrong("band: '64'", &format!("band: {band}"));
        assert!(message.contains("from 1 to 1000"), "{band}: {message}");
    }
    let message = wrong(", band: '64'", "");
    assert!(message.contains("band"), "{message}");
    for gap in ["'0'", "'65'", "'016'", "'+16'", "'1.5'", "16"] {
        let message = wrong("max_gap: '16'", &format!("max_gap: {gap}"));
        assert!(
            message.contains("from 1 to 64") || message.contains("string"),
            "{gap}: {message}"
        );
    }
    let message = wrong(", max_gap: '16'", "");
    assert!(message.contains("max_gap"), "{message}");
    for gap in ["1", "64"] {
        let text = PASEO.replacen("max_gap: '16'", &format!("max_gap: '{gap}'"), 1);
        assert!(load(&text).is_ok(), "{gap}");
    }
    let message = wrong("max_gap: '16' }", "max_gap: '16', x: '1' }");
    assert!(message.contains('x'), "{message}");
}

#[test]
fn an_example_value_needs_a_method() {
    let text = "id: a\nbundle_ids: [a]\ncategory: x\ntitle: { patterns: ['^(?P<s>.+)$'] }\nexamples: [{title: t, method_value: v, expect: {s: t}}]\n";
    let message = load(text).expect_err("rejected");
    assert!(message.contains("names no `method`"), "{message}");
}

#[test]
fn a_profile_with_app_names_must_not_name_a_method() {
    let text = PASEO.replacen(
        "bundle_ids: [sh.paseo.desktop]\n",
        "bundle_ids: [sh.paseo.desktop]\napp_names: [Paseo]\n",
        1,
    );
    let message = load(&text).expect_err("rejected");
    assert!(message.contains("must not name a `method`"), "{message}");
}

#[test]
fn a_family_member_does_not_inherit_the_method() {
    let base = PASEO.replace("id: paseo\n", "id: paseo\nfamily: paseo\n");
    let member = "id: paseo-beta\nfamily: paseo\nbundle_ids: [sh.paseo.beta]\nentity: { kind: session, from: '{session}' }\nexamples: [{title: 'x', expect: {session: x}}]\n";
    let sources = [
        Source {
            kind: Kind::App,
            path: "a.yaml",
            text: &base,
        },
        Source {
            kind: Kind::App,
            path: "b.yaml",
            text: member,
        },
    ];
    let catalog = Catalog::load(&sources).expect("loads");
    assert!(
        catalog
            .app("sh.paseo.beta", "")
            .expect("member")
            .method()
            .is_none()
    );
    assert!(
        catalog
            .app("sh.paseo.desktop", "")
            .expect("base")
            .method()
            .is_some()
    );
}

#[test]
fn the_embedded_methods_are_every_method_in_catalog_apps() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../catalog/apps");
    let mut named = Vec::new();
    for entry in fs::read_dir(root).expect("directory") {
        let path = entry.expect("entry").path();
        let text = fs::read_to_string(&path).expect("profile");
        // Parsed as plain YAML: a family member cannot load without its base,
        // and only the two top-level keys matter here.
        let profile: serde_json::Value = serde_saphyr::from_str(&text).expect("YAML");
        if profile.get("method").is_some() {
            let id = profile["id"].as_str().expect("id").to_owned();
            named.push(id);
        }
    }
    named.sort();
    let mut embedded: Vec<String> = built_in_methods().into_iter().map(|m| m.profile).collect();
    embedded.dedup();
    embedded.sort();
    assert_eq!(named, embedded);
}
