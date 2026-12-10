//! Behavior of the loader and extraction on synthetic profiles.

use horarium_catalog::{Catalog, Entity, Kind, LoadError, MAX_INPUT_BYTES, Source};

const VSCODE: &str = include_str!("../../../catalog/apps/vscode.yaml");
const GITHUB: &str = include_str!("../../../catalog/sites/github.com.yaml");

/// A fork that only adds its identifiers and examples.
const FORK: &str = "\
id: vscodium
family: vscode
bundle_ids: [com.vscodium]
examples:
  - title: '● main.rs — demo'
    expect: { file: 'main.rs', workspace: 'demo' }
";

const SEARCH: &str = "\
hosts: [search.example]
category: research
url:
  patterns:
    - '^/find\\?q=(?P<query>[^&]*)(&lang=(?P<lang>[^&]*))?'
    - '^/(?P<section>[^/?]+)'
  keep_query: [q, lang]
examples:
  - url: 'https://search.example/find?q=rust'
    expect: { query: 'rust' }
";

fn load(files: &[(Kind, &str)]) -> Result<Catalog, Vec<LoadError>> {
    let names: Vec<String> = (0..files.len()).map(|i| format!("{i}.yaml")).collect();
    let sources: Vec<_> = files
        .iter()
        .zip(&names)
        .map(|(&(kind, text), path)| Source { kind, path, text })
        .collect();
    Catalog::load(&sources)
}

fn first_error(kind: Kind, text: &str) -> LoadError {
    load(&[(kind, text)])
        .expect_err("profile is rejected")
        .remove(0)
}

#[test]
fn a_profile_without_examples_is_rejected() {
    let without = &VSCODE[..VSCODE.find("examples:").unwrap()];
    for text in [without.to_owned(), format!("{without}examples: []\n")] {
        let error = first_error(Kind::App, &text);
        assert_eq!(error.field, "examples", "{error}");
    }
    let site = &GITHUB[..GITHUB.find("examples:").unwrap()];
    assert_eq!(first_error(Kind::Site, site).field, "examples");
    // A family member does not inherit them either.
    let fork = &FORK[..FORK.find("examples:").unwrap()];
    let errors = load(&[(Kind::App, VSCODE), (Kind::App, fork)]).unwrap_err();
    assert_eq!(
        errors[0].to_string(),
        "1.yaml:1: examples: required field is missing"
    );
}

#[test]
fn backreferences_and_lookaround_are_rejected() {
    // ADR-0005: only patterns that run in linear time load.
    for pattern in [r"(a)\1", "a(?=b)", "a(?!b)", "(?<=a)b", "(?<!a)b"] {
        let text = format!(
            "id: a\nbundle_ids: [a]\ncategory: x\ntitle:\n  patterns: ['{pattern}']\nexamples: [{{title: t, expect: {{}}}}]\n"
        );
        let error = first_error(Kind::App, &text).to_string();
        assert!(error.contains("invalid pattern"), "{pattern}: {error:?}");
    }
}

#[test]
fn errors_name_the_file_line_and_field() {
    let cases = [
        (
            "id: a\nbundle_ids: [a]\ncategory: x\ntitle:\n  patterns:\n    - 'ok'\n    - '('\nexamples: [{title: t, expect: {}}]\n",
            "0.yaml:7: title.patterns[1]: invalid pattern",
        ),
        (
            "id: a\nbundle_ids: [a]\ncategory: x\ntitel: {}\nexamples: [{title: t, expect: {}}]\n",
            "0.yaml:4: titel: unknown field",
        ),
        (
            "id: a\nbundle_ids: [a]\ncategory: x\nexamples:\n  - title: t\n    expect: { pr: 42 }\n",
            "0.yaml:6: examples[0].expect.pr: expected a string; put the value in quotes",
        ),
        (
            "id: a\nbundle_ids: [a]\ncategory: x\nentity: { kind: k, from: '{nope}' }\nexamples: [{title: t, expect: {}}]\n",
            "0.yaml:4: entity.from: no pattern captures `nope`",
        ),
        (
            "id: a\nbundle_ids: [a]\ncategory: x\nentity:\n  kind: k\n  from: '{nope}'\nexamples: [{title: t, expect: {}}]\n",
            "0.yaml:6: entity.from: no pattern captures `nope`",
        ),
        (
            "id: a\nbundle_ids: [a]\nexamples: [{title: t, expect: {}}]\n",
            "0.yaml:1: category: required field is missing",
        ),
        (
            "id: a\nfamily: ghost\nbundle_ids: [a]\nexamples: [{title: t, expect: {}}]\n",
            "0.yaml:2: family: no valid profile has the id `ghost`",
        ),
        ("id: &x a\n", "0.yaml:1: anchors and tags are not allowed"),
        ("id: a\nid: b\n", "0.yaml:2: duplicate key `id`"),
        ("id: [\n", "0.yaml:2: invalid YAML"),
        ("", "0.yaml:1: the file is empty"),
    ];
    for (text, expected) in cases {
        let error = first_error(Kind::App, text).to_string();
        assert!(error.starts_with(expected), "{error:?} vs {expected:?}");
    }
}

#[test]
fn a_site_entity_error_points_at_the_template() {
    let text = "hosts: [a.example]\ncategory: x\nentity:\n  kind: k\n  from: '{nope}'\n\
                examples: [{url: 'https://a.example/', expect: {}}]\n";
    assert_eq!(
        first_error(Kind::Site, text).to_string(),
        "0.yaml:5: entity.from: no pattern captures `nope`"
    );
}

#[test]
fn identifiers_belong_to_one_profile() {
    let copy = FORK.replace("com.vscodium", "com.microsoft.VSCode");
    let errors = load(&[(Kind::App, VSCODE), (Kind::App, &copy)]).unwrap_err();
    assert_eq!(errors[0].field, "bundle_ids");
    let errors = load(&[(Kind::Site, GITHUB), (Kind::Site, GITHUB)]).unwrap_err();
    assert_eq!(errors[0].field, "hosts");
    let errors = load(&[(Kind::App, VSCODE), (Kind::App, VSCODE)]).unwrap_err();
    assert!(errors.iter().any(|error| error.field == "id"));
}

#[test]
fn a_bundle_id_repeated_in_one_profile_is_listed_twice() {
    let twice = FORK.replace("[com.vscodium]", "[com.vscodium, com.vscodium]");
    let errors = load(&[(Kind::App, VSCODE), (Kind::App, &twice)]).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].field, "bundle_ids[1]");
    assert_eq!(errors[0].message, "listed twice");
}

#[test]
fn a_failing_example_produces_a_readable_diff() {
    let broken = VSCODE.replace(
        "expect: { file: 'README.md', workspace: 'shop' }",
        "expect: { workspace: 'store', branch: 'main' }",
    );
    let failures = load(&[(Kind::App, &broken)])
        .unwrap()
        .run_examples()
        .unwrap_err();
    assert_eq!(failures.len(), 1);
    assert_eq!(
        failures[0].to_string(),
        "0.yaml:14: examples[1] does not match\n  \
         input:           \"README.md — shop\"\n  \
         matched against: \"README.md — shop\"\n  \
         branch: expected \"main\", got nothing\n  \
         file: expected nothing, got \"README.md\"\n  \
         workspace: expected \"store\", got \"shop\""
    );
}

#[test]
fn a_site_example_on_another_host_fails_even_with_nothing_expected() {
    let stray = GITHUB.replace("'https://github.com/'", "'https://elsewhere.example/'");
    let failures = load(&[(Kind::Site, &stray)])
        .unwrap()
        .run_examples()
        .unwrap_err();
    assert_eq!(
        failures[0].to_string(),
        "0.yaml:19: examples[3] does not match\n  \
         input:           \"https://elsewhere.example/\"\n  \
         the profile does not apply: not an http(s) address on one of its `hosts`"
    );
}

#[test]
fn a_family_member_inherits_and_overrides_only_what_it_declares() {
    // Order does not matter: the member is listed before its base.
    let catalog = load(&[(Kind::App, FORK), (Kind::App, VSCODE)]).unwrap();
    catalog.run_examples().unwrap();
    let fork = catalog.app("com.vscodium").unwrap();
    assert_eq!(fork.category(), "development");
    assert_eq!(fork.family(), Some("vscode"));
    assert_eq!(fork.bundle_ids(), ["com.vscodium"]);
    assert_eq!(
        fork.extract("● a.rs — demo").entity,
        Some(Entity {
            kind: "workspace".into(),
            id: "demo".into()
        })
    );

    // Declaring `strip` replaces that list; patterns and entity stay.
    let custom = FORK
        .replace("examples:", "title:\n  strip: ['^\\* ']\nexamples:")
        .replace("● main.rs", "* main.rs");
    let catalog = load(&[(Kind::App, VSCODE), (Kind::App, &custom)]).unwrap();
    catalog.run_examples().unwrap();
    let fork = catalog.app("com.vscodium").unwrap();
    assert_eq!(fork.extract("● a.rs — demo").fields["file"], "● a.rs");
    let base = catalog.app("com.microsoft.VSCode").unwrap();
    assert_eq!(base.extract("● a.rs — demo").fields["file"], "a.rs");
}

#[test]
fn a_member_cannot_drop_a_field_the_inherited_entity_needs() {
    let custom = FORK.replace(
        "examples:",
        "title:\n  patterns: ['(?P<file>.+)']\nexamples:",
    );
    let errors = load(&[(Kind::App, VSCODE), (Kind::App, &custom)]).unwrap_err();
    assert_eq!(errors[0].field, "entity.from");
}

#[test]
fn families_do_not_chain() {
    let grandchild = FORK
        .replace("id: vscodium", "id: other")
        .replace("family: vscode", "family: vscodium")
        .replace("com.vscodium", "other");
    let errors = load(&[
        (Kind::App, VSCODE),
        (Kind::App, FORK),
        (Kind::App, &grandchild),
    ])
    .unwrap_err();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].field, "family");
}

#[test]
fn query_and_fragment_are_stripped_unless_allow_listed() {
    let catalog = load(&[(Kind::Site, SEARCH), (Kind::Site, GITHUB)]).unwrap();
    let clean = |url| catalog.sanitize_url(url).unwrap().to_string();

    assert_eq!(
        clean("https://github.com/a/b?token=s3cret&q=x#frag"),
        "https://github.com/a/b"
    );
    assert_eq!(
        clean("https://unknown.example/p?q=x#frag"),
        "https://unknown.example/p"
    );
    assert_eq!(
        clean("https://user:pw@search.example./find?session=1&lang=en&Q=no&q=rust#r"),
        "https://search.example./find?q=rust&lang=en"
    );
    assert_eq!(
        clean("https://search.example/find?session=1"),
        "https://search.example/find"
    );

    // Patterns see only what survived, in the order of `keep_query`.
    let (_, found) = catalog
        .extract_url("https://search.example/find?lang=en&x=1&q=rust")
        .unwrap();
    assert_eq!(found.text.as_deref(), Some("/find?q=rust&lang=en"));
    assert_eq!(found.fields["lang"], "en");
    let (_, found) = catalog
        .extract_url("https://github.com/acme/shop?tab=readme")
        .unwrap();
    assert_eq!(found.text.as_deref(), Some("/acme/shop"));
    assert_eq!(found.fields["repo"], "shop");
}

#[test]
fn only_web_addresses_of_known_hosts_match() {
    let catalog = load(&[(Kind::Site, GITHUB)]).unwrap();
    for url in ["file:///acme/shop", "data:text/plain,secret", "not a url"] {
        assert!(catalog.sanitize_url(url).is_none(), "{url}");
        assert!(catalog.extract_url(url).is_none(), "{url}");
    }
    assert!(catalog.extract_url("https://gist.github.com/a/b").is_none());
    assert!(catalog.extract_url("https://GitHub.com/a/b").is_some());
}

#[test]
fn oversized_input_yields_nothing() {
    let catalog = load(&[(Kind::App, VSCODE)]).unwrap();
    let title = format!("{} — demo", "a".repeat(MAX_INPUT_BYTES));
    let found = catalog.app("com.microsoft.VSCode").unwrap().extract(&title);
    assert!(!found.matched && found.fields.is_empty() && found.entity.is_none());
    assert_eq!(found.text, None, "no pattern saw the input");

    let long = VSCODE.replace("title: 'README.md — shop'", &format!("title: '{title}'"));
    let failures = load(&[(Kind::App, &long)])
        .unwrap()
        .run_examples()
        .unwrap_err();
    assert_eq!(failures[0].matched_against, None);
    assert!(failures[0].too_long);
    assert!(
        failures[0].to_string().contains(&format!(
            "longer than {MAX_INPUT_BYTES} bytes: no pattern was tried"
        )),
        "{}",
        failures[0]
    );
}
