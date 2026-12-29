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
        site("hosts: [github.com]", "hosts: ['café.com']"),
        site("hosts: [github.com]", "hosts: ['[abc]']"),
        site("hosts: [github.com]", "hosts: ['[::::]']"),
        site("hosts: [github.com]", "hosts: ['[::1]']"),
        site("hosts: [github.com]", "hosts: ['a+b.example']"),
        site("hosts: [github.com]", "hosts: ['-a.example']"),
        site("hosts: [github.com]", "hosts: ['_a.example']"),
        app("kind: workspace", &format!("kind: {}", "a".repeat(33))),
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
fn schema_and_loader_accept_the_same_ascii_host_characters() {
    for host in ["a_b-1.example", "a.b_c.example", "1a.example", "a-.example"] {
        let text = GITHUB.replacen("hosts: [github.com]", &format!("hosts: ['{host}']"), 1);
        assert_eq!(accepted_by_both(Kind::Site, &text), (true, true), "{host}");
    }
}

#[test]
fn schema_and_loader_reject_the_same_ascii_host_characters() {
    for host in [
        "a<b.example",
        "a>b.example",
        "a\\b.example",
        "a^b.example",
        "a|b.example",
        "a[b.example",
        "a]b.example",
        "a[b].example",
        "a*b.example",
        "a+b.example",
        "a~b.example",
        "a!b.example",
        "a\"b.example",
        "a`b.example",
        "a{b}.example",
        "a$b.example",
        "a&b.example",
        "a(b).example",
        "a,b.example",
        "a;b.example",
        "a=b.example",
        "a''b.example",
    ] {
        let text = GITHUB.replacen("hosts: [github.com]", &format!("hosts: ['{host}']"), 1);
        assert_eq!(
            accepted_by_both(Kind::Site, &text),
            (false, false),
            "{host}"
        );
    }
}

/// ADR-0022: every host that loads must give an entity key source.
#[test]
fn schema_and_loader_agree_on_the_entity_key_source_grammar() {
    let with_hosts = |hosts: &str| GITHUB.replacen("hosts: [github.com]", hosts, 1);
    let label_run = |n: usize| {
        let mut host = String::new();
        while host.len() + 64 < n {
            host.push_str(&"a".repeat(63));
            host.push('.');
        }
        host.push_str(&"a".repeat(n - host.len()));
        host
    };
    for (hosts, accepted) in [
        ("hosts: ['[::1]']".to_owned(), false),
        ("hosts: ['[1.2.3.4:80]']".to_owned(), false),
        ("hosts: ['a+b.example']".to_owned(), false),
        ("hosts: ['-a.example']".to_owned(), false),
        ("hosts: ['_a.example']".to_owned(), false),
        ("hosts: ['a-b_c.example']".to_owned(), true),
        ("hosts: ['*.-a.example']".to_owned(), false),
        ("hosts: ['*._a.example']".to_owned(), false),
        ("hosts: ['*.a-b.example']".to_owned(), true),
        (format!("hosts: ['{}']", label_run(253)), true),
        (format!("hosts: ['{}']", label_run(254)), false),
        (format!("hosts: ['*.{}']", label_run(253)), true),
        (format!("hosts: ['*.{}']", label_run(254)), false),
    ] {
        assert_eq!(
            accepted_by_both(Kind::Site, &with_hosts(&hosts)),
            (accepted, accepted),
            "{}",
            &hosts[..hosts.len().min(60)]
        );
    }
}

/// ADR-0022: an entity kind is at most 32 bytes. The schema's `maxLength`
/// counts code points, so the two agree only while `name` stays ASCII; the
/// non-ASCII rows fail if it is ever widened.
#[test]
fn schema_and_loader_agree_on_the_entity_kind_length() {
    assert!(VSCODE.contains("kind: workspace"));
    assert!(GITHUB.contains("kind: repo,"));
    for (kind, accepted) in [
        ("a".repeat(32), true),
        ("a".repeat(33), false),
        (format!("{}é", "a".repeat(30)), false),
        ("é".repeat(20), false),
    ] {
        let text = VSCODE.replacen("kind: workspace", &format!("kind: {kind}"), 1);
        assert_eq!(
            accepted_by_both(Kind::App, &text),
            (accepted, accepted),
            "{} bytes",
            kind.len()
        );
        let text = GITHUB.replacen("kind: repo,", &format!("kind: {kind},"), 1);
        assert_eq!(
            accepted_by_both(Kind::Site, &text),
            (accepted, accepted),
            "site, {} bytes",
            kind.len()
        );
    }
}

#[test]
fn schema_and_loader_agree_on_wildcard_hosts() {
    let with_hosts = |hosts: &str| GITHUB.replacen("hosts: [github.com]", hosts, 1);
    for (hosts, accepted) in [
        ("hosts: ['*.github.com']", true),
        ("hosts: ['*.github.co.uk', github.com]", true),
        ("hosts: ['*.com']", false),
        ("hosts: ['*']", false),
        ("hosts: ['*.']", false),
        ("hosts: ['*..github.com']", false),
        ("hosts: ['*.GitHub.com']", false),
        ("hosts: ['**.github.com']", false),
        ("hosts: ['*.*.github.com']", false),
        ("hosts: ['a*.github.com']", false),
        ("hosts: ['github.*.com']", false),
        ("hosts: ['*github.com']", false),
        ("hosts: ['*.github.com.']", false),
        ("hosts: ['*.[::1]']", false),
    ] {
        assert_eq!(
            accepted_by_both(Kind::Site, &with_hosts(hosts)),
            (accepted, accepted),
            "{hosts}"
        );
    }
}

#[test]
fn only_the_loader_rejects_a_wildcard_suffix_ending_in_digits() {
    let with_hosts = |hosts: &str| GITHUB.replacen("hosts: [github.com]", hosts, 1);
    for hosts in ["hosts: ['*.1.2.3.4']", "hosts: ['*.example.123']"] {
        assert_eq!(
            accepted_by_both(Kind::Site, &with_hosts(hosts)),
            (true, false),
            "{hosts}"
        );
    }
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

const CURSOR: &str = include_str!("../../../catalog/apps/cursor.yaml");

#[test]
fn schema_and_loader_agree_on_app_names() {
    // Standalone: the loader would need the VS Code base for `family`.
    let cursor = CURSOR.replace("family: vscode", "category: development");
    assert_eq!(accepted_by_both(Kind::App, &cursor), (true, true));
    let app = |from: &str, to: &str| {
        assert!(cursor.contains(from), "{from}");
        cursor.replacen(from, to, 1)
    };
    let without_names = app("app_names: [Cursor]\n", "");
    let cases = [
        // A ToDesktop bundle id needs the application name.
        without_names.clone(),
        app("app_names: [Cursor]", "app_names: []"),
        app("app_names: [Cursor]", "app_names: ['']"),
        app("app_names: [Cursor]", "app_names: [' Cursor']"),
        app("app_names: [Cursor]", "app_names: ['Cursor ']"),
        app("app_names: [Cursor]", "app_names: [Cursor, Cursor]"),
        app("app_names: [Cursor]", "app_names: [7]"),
        app("app_name: 'Grok Build'", "app_name: ''"),
        app("app_name: 'Grok Build'", "app_name: ' Grok Build'"),
        // A negative example is not positive as well.
        app(
            "  - app_name: 'Grok Build'\n",
            "  - app_name: 'Grok Build'\n    expect: {}\n",
        ),
        // A negative example reads no method value.
        app(
            "  - app_name: 'Grok Build'\n",
            "  - app_name: 'Grok Build'\n    method_value: 'x'\n",
        ),
        app(
            "  - app_name: 'Grok Build'\n",
            "  - app_name: 'Grok Build'\n    expect: {}\n    method_value: 'x'\n",
        ),
        // An example needs `expect` or `app_name`.
        app(
            "  - app_name: 'Grok Build'\n    title: 'parser.rs — orchard'",
            "  - title: 'x'",
        ),
        // A negative example needs `app_names` in the profile.
        without_names.replace("com.todesktop.230313mzl4w4u92", "other.app"),
    ];
    for text in cases {
        assert_eq!(accepted_by_both(Kind::App, &text), (false, false), "{text}");
    }
    // Another bundle id needs neither.
    let other = without_names
        .replace("com.todesktop.230313mzl4w4u92", "other.app")
        .replace(
            "  - app_name: 'Grok Build'\n    title: 'parser.rs — orchard'\n",
            "",
        );
    assert_eq!(accepted_by_both(Kind::App, &other), (true, true));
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

const PASEO: &str = include_str!("../../../catalog/apps/paseo.yaml");

#[test]
fn schema_and_loader_agree_on_the_method_slot() {
    assert_eq!(accepted_by_both(Kind::App, PASEO), (true, true));
    let wrong = |from: &str, to: &str| {
        assert!(PASEO.contains(from), "{from}");
        PASEO.replacen(from, to, 1)
    };
    let cases = [
        wrong("name: ax_field", "name: walk_everything"),
        wrong("ancestor_levels: '16'", "ancestor_levels: 12"),
        wrong("ancestor_levels: '16'", "ancestor_levels: '0'"),
        wrong("ancestor_levels: '16'", "ancestor_levels: '33'"),
        wrong("ancestor_levels: '16'", "ancestor_levels: 'many'"),
        wrong("ancestor_levels: '16'", "ancestor_levels: '012'"),
        wrong("ancestor_levels: '16'", "ancestor_levels: '+12'"),
        wrong("band: '64'", "band: 64"),
        wrong("band: '64'", "band: '0'"),
        wrong("band: '64'", "band: '1001'"),
        wrong("band: '64'", "band: '064'"),
        wrong("band: '64'", "band: '+64'"),
        wrong(", band: '64'", ""),
        wrong("max_gap: '16'", "max_gap: 16"),
        wrong("max_gap: '16'", "max_gap: '0'"),
        wrong("max_gap: '16'", "max_gap: '65'"),
        wrong("max_gap: '16'", "max_gap: '016'"),
        wrong("max_gap: '16'", "max_gap: '+16'"),
        wrong("max_gap: '16'", "max_gap: '1.5'"),
        wrong(", max_gap: '16'", ""),
        wrong("max_gap: '16' }", "max_gap: '16', depth: '3' }"),
        wrong("field: project, ", ""),
        wrong("field: project", "field: Project"),
        wrong("method_value: 'tidepool'", "method_value: 7"),
        // Consent is per bundle id, so a shared id cannot name a method.
        PASEO.replacen(
            "bundle_ids: [sh.paseo.desktop]\n",
            "bundle_ids: [sh.paseo.desktop]\napp_names: [Paseo]\n",
            1,
        ),
        // An example value needs a method in the profile.
        "id: a\nbundle_ids: [a]\ncategory: x\ntitle: { patterns: ['^(?P<s>.+)$'] }\nexamples: [{title: t, method_value: v, expect: {s: t}}]\n".to_owned(),
    ];
    for text in cases {
        assert_eq!(accepted_by_both(Kind::App, &text), (false, false), "{text}");
    }
    for gap in ["1", "9", "10", "59", "60", "64"] {
        let text = wrong("max_gap: '16'", &format!("max_gap: '{gap}'"));
        assert_eq!(accepted_by_both(Kind::App, &text), (true, true), "{gap}");
    }
}
