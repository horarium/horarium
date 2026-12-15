//! `catalog/schema.json` is what editors validate against, so it must agree
//! with the loader.

use horarium_catalog::{Catalog, Kind, Source};
use serde_json::Value;

const SCHEMA: &str = include_str!("../../../catalog/schema.json");
const VSCODE: &str = include_str!("../../../catalog/apps/vscode.yaml");
const GITHUB: &str = include_str!("../../../catalog/sites/github.com.yaml");

fn accepted_by_both(kind: Kind, text: &str) -> (bool, bool) {
    let schema: Value = serde_json::from_str(SCHEMA).expect("schema is JSON");
    let validator = jsonschema::validator_for(&schema).expect("schema is valid");
    let profile: Value = serde_saphyr::from_str(text).expect("test profile is YAML");
    let source = Source {
        kind,
        path: "p.yaml",
        text,
    };
    (
        validator.is_valid(&profile),
        Catalog::load(&[source]).is_ok(),
    )
}

#[test]
fn shipped_profiles_satisfy_the_schema() {
    assert_eq!(accepted_by_both(Kind::App, VSCODE), (true, true));
    assert_eq!(accepted_by_both(Kind::Site, GITHUB), (true, true));
}

#[test]
fn schema_and_loader_reject_the_same_mistakes() {
    let app = |from: &str, to: &str| {
        assert!(VSCODE.contains(from), "{from}");
        (Kind::App, VSCODE.replacen(from, to, 1))
    };
    let site = |from: &str, to: &str| {
        assert!(GITHUB.contains(from), "{from}");
        (Kind::Site, GITHUB.replacen(from, to, 1))
    };
    let without_examples = &VSCODE[..VSCODE.find("examples:").unwrap()];
    let cases = [
        (Kind::App, without_examples.to_owned()),
        (Kind::App, format!("{without_examples}examples: []\n")),
        app("id: vscode", "id: VS Code"),
        app("category: development", "colour: red"),
        app("category: development", "category: 7"),
        app(
            "bundle_ids: [com.microsoft.VSCode, com.microsoft.VSCodeInsiders]",
            "bundle_ids: []",
        ),
        app("kind: workspace, ", ""),
        app(
            "bundle_ids: [com.microsoft.VSCode, com.microsoft.VSCodeInsiders]",
            "bundle_ids: [com.microsoft.VSCode, com.microsoft.VSCode]",
        ),
        app("from: '{workspace}'", "from: 'fixed'"),
        app("from: '{workspace}'", "from: '{workspace}/{file'"),
        app("from: '{workspace}'", "from: 'a}{workspace}'"),
        app("from: '{workspace}'", "from: '{{workspace}}'"),
        app("expect: {}", "other: {}"),
        site("hosts: [github.com]", "hosts: [GitHub.com]"),
        site("hosts: [github.com]", "hosts: ['github.com.']"),
        site("hosts: [github.com]", "hosts: ['https://github.com']"),
        site("hosts: [github.com]", "hosts: ['github..com']"),
        site("hosts: [github.com]", "hosts: ['git%hub.com']"),
        site("category: development\n", ""),
        site("url:\n", "url:\n  keep_query: ['a=b']\n"),
        site("pr: '42' }", "pr: 42 }"),
        site("url:\n", "url:\n  keep_query: ['search term']\n"),
        app(
            "strip: ['^● ']",
            &format!("strip: [{}]", ["a"; 33].join(", ")),
        ),
    ];
    for (kind, text) in cases {
        assert_eq!(accepted_by_both(kind, &text), (false, false), "{text}");
    }
}

#[test]
fn schema_and_loader_accept_an_ip_literal_host() {
    let text = GITHUB.replacen("hosts: [github.com]", "hosts: ['[::1]']", 1);
    assert_eq!(accepted_by_both(Kind::Site, &text), (true, true));
}

#[test]
fn schema_and_loader_agree_on_entity_fallback() {
    let text = "\
id: a
bundle_ids: [a]
category: x
title:
  patterns: ['^(?P<chat>.+) @ (?P<account>.+)$', '^.+']
entity: { kind: chat, from: '{chat}', fallback: 'fixed' }
examples:
  - {title: 'a @ b', expect: {chat: a, account: b}}
  - {title: only, expect: {}}
";
    assert_eq!(accepted_by_both(Kind::App, text), (true, true));
    assert_eq!(
        accepted_by_both(
            Kind::App,
            &text.replace("fallback: 'fixed'", "fallback: ''")
        ),
        (false, false)
    );
    assert_eq!(
        accepted_by_both(
            Kind::App,
            &text.replace("fallback: 'fixed'", "fallback: \" \\t\"")
        ),
        (false, false)
    );
    assert_eq!(
        accepted_by_both(Kind::App, &text.replace("fallback: 'fixed'", "fallback: 1")),
        (false, false)
    );
}

#[test]
fn schema_accepts_a_minimal_family_member() {
    let base =
        "id: a\nfamily: a\nbundle_ids: [a]\ncategory: x\nexamples: [{title: t, expect: {}}]\n";
    assert_eq!(accepted_by_both(Kind::App, base), (true, true));
    let schema: Value = serde_json::from_str(SCHEMA).unwrap();
    let member: Value = serde_saphyr::from_str(
        "id: b\nfamily: a\nbundle_ids: [b]\nexamples: [{title: t, expect: {}}]\n",
    )
    .unwrap();
    assert!(jsonschema::is_valid(&schema, &member));
}
