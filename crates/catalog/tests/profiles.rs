//! Behavior of the loader and extraction on synthetic profiles.

use horarium_catalog::{Catalog, Entity, Kind, LoadError, MAX_INPUT_BYTES, Source};

const VSCODE: &str = include_str!("../../../catalog/apps/vscode.yaml");
const GITHUB: &str = include_str!("../../../catalog/sites/github.com.yaml");
const WIKIPEDIA: &str = include_str!("../../../catalog/sites/wikipedia.org.yaml");
const TELEGRAM: &str = include_str!("../../../catalog/apps/telegram.yaml");
const SLACK: &str = include_str!("../../../catalog/apps/slack.yaml");
const WHATSAPP: &str = include_str!("../../../catalog/apps/whatsapp.yaml");
const TEAMS: &str = include_str!("../../../catalog/apps/teams.yaml");
const MAIL: &str = include_str!("../../../catalog/apps/mail.yaml");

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
fn an_inherited_entity_error_points_at_the_base_template() {
    // The member replaces the patterns, so the inherited `{workspace}` is no
    // longer captured. The template is in the base's file (`0.yaml`).
    let member = "id: m\nfamily: vscode\nbundle_ids: [m]\ntitle:\n  patterns: ['^(?P<file>.+)$']\n\
                  examples: [{title: t, expect: {file: t}}]\n";
    let errors = load(&[(Kind::App, VSCODE), (Kind::App, member)]).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(
        errors[0].to_string(),
        "0.yaml:10: entity.from: no pattern of `m` captures `workspace`"
    );
}

#[test]
fn a_family_base_needs_its_own_category() {
    let text = VSCODE.replace("category: development\n", "");
    let error = first_error(Kind::App, &text);
    assert_eq!(
        error.to_string(),
        "0.yaml:2: category: required field is missing"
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
fn a_rejected_profile_reports_one_bundle_ids_error() {
    let other = FORK
        .replace("id: vscodium", "id: other")
        .replace("com.vscodium", "com.other");
    let both = FORK
        .replace("id: vscodium", "id: clash")
        .replace("[com.vscodium]", "[com.vscodium, com.other]");
    let errors = load(&[
        (Kind::App, VSCODE),
        (Kind::App, FORK),
        (Kind::App, &other),
        (Kind::App, &both),
    ])
    .unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].field, "bundle_ids");
    assert_eq!(errors[0].file, "3.yaml");
    assert_eq!(
        errors[0].message,
        "`com.vscodium` already belongs to another profile"
    );

    // The rejected profile claims none of its ids, including ones after the
    // first clash, so a later profile can take them.
    let mixed = FORK
        .replace("id: vscodium", "id: mixed")
        .replace("[com.vscodium]", "[com.vscodium, com.free]");
    let later = FORK
        .replace("id: vscodium", "id: later")
        .replace("com.vscodium", "com.free");
    let errors = load(&[
        (Kind::App, VSCODE),
        (Kind::App, FORK),
        (Kind::App, &mixed),
        (Kind::App, &later),
    ])
    .unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].field, "bundle_ids");
    assert_eq!(errors[0].file, "2.yaml");
    assert_eq!(
        errors[0].message,
        "`com.vscodium` already belongs to another profile"
    );

    // The same holds when the clash comes after an id that was free.
    let free_first = FORK
        .replace("id: vscodium", "id: free_first")
        .replace("[com.vscodium]", "[com.free, com.vscodium]");
    let errors = load(&[
        (Kind::App, VSCODE),
        (Kind::App, FORK),
        (Kind::App, &free_first),
        (Kind::App, &later),
    ])
    .unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].file, "2.yaml");
    assert_eq!(
        errors[0].message,
        "`com.vscodium` already belongs to another profile"
    );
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
    let fork = catalog.app("com.vscodium", "").unwrap();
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
    let fork = catalog.app("com.vscodium", "").unwrap();
    assert_eq!(fork.extract("● a.rs — demo").fields["file"], "● a.rs");
    let base = catalog.app("com.microsoft.VSCode", "").unwrap();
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
fn wikipedia_mobile_hosts_are_not_claimed() {
    // `*.wikipedia.org` matches one label, so `en.m.wikipedia.org` is not a
    // host of the profile. A site example on that host would fail to load;
    // the catalog simply does not apply, which yields no fields.
    let catalog = load(&[(Kind::Site, WIKIPEDIA)]).unwrap();
    assert!(
        catalog
            .extract_url("https://en.m.wikipedia.org/wiki/Time_tracking")
            .is_none()
    );
    let (_, found) = catalog
        .extract_url("https://en.wikipedia.org/wiki/Time_tracking")
        .unwrap();
    assert_eq!(found.fields["article"], "Time_tracking");
    assert_eq!(found.fields["subdomain"], "en");
}

/// A wildcard site whose entity keeps the organization.
const WILDCARD: &str = "\
hosts: ['*.tracker.example']
category: project-management
url:
  patterns:
    - '^/browse/(?P<issue>[A-Z]+-\\d+)'
entity: { kind: task, from: '{subdomain}/{issue}' }
examples:
  - url: 'https://acme.tracker.example/browse/SHP-1'
    expect: { subdomain: 'acme', issue: 'SHP-1' }
";

fn wildcard_with_hosts(hosts: &str) -> String {
    WILDCARD.replacen("hosts: ['*.tracker.example']", hosts, 1)
}

#[test]
fn a_wildcard_host_matches_one_label_only() {
    let catalog = load(&[(Kind::Site, WILDCARD)]).unwrap();
    catalog.run_examples().unwrap();
    for host in ["acme.tracker.example", "a-b.tracker.example"] {
        assert!(catalog.site(host).is_some(), "{host}");
    }
    for host in [
        "tracker.example",
        "a.b.tracker.example",
        "xtracker.example",
        "acme.tracker.example.evil.test",
        ".tracker.example",
        "example",
    ] {
        assert!(catalog.site(host).is_none(), "{host}");
    }
    let long = format!("{}.tracker.example", "a".repeat(64));
    assert!(catalog.site(&long).is_none());
    assert!(
        catalog
            .site(&format!("{}.tracker.example", "a".repeat(63)))
            .is_some()
    );
    for url in [
        "https://tracker.example/browse/SHP-1",
        "https://a.b.tracker.example/browse/SHP-1",
        "https://tracker.example./browse/SHP-1",
    ] {
        assert!(catalog.extract_url(url).is_none(), "{url}");
    }
    // A trailing dot is the same site, as for an exact host.
    assert!(
        catalog
            .extract_url("https://acme.tracker.example./browse/SHP-1")
            .is_some()
    );
}

#[test]
fn the_wildcard_label_keeps_organizations_apart() {
    let catalog = load(&[(Kind::Site, WILDCARD)]).unwrap();
    let entity = |url: &str| catalog.extract_url(url).unwrap().1.entity.unwrap();
    let acme = entity("https://acme.tracker.example/browse/SHP-1");
    let other = entity("https://other.tracker.example/browse/SHP-1");
    assert_eq!(acme.id, "acme/SHP-1");
    assert_eq!(other.id, "other/SHP-1");
    // The label is a field only when a pattern matched.
    let (_, found) = catalog
        .extract_url("https://acme.tracker.example/login")
        .unwrap();
    assert!(!found.matched);
    assert!(found.fields.is_empty());
    assert!(found.entity.is_none());
}

#[test]
fn a_wildcard_host_needs_a_domain_of_two_labels() {
    for hosts in [
        "hosts: ['*.example']",
        "hosts: ['*']",
        "hosts: ['*.1.2.3.4']",
        "hosts: ['*.[::1]']",
        "hosts: ['*.Tracker.example']",
        "hosts: ['*.tracker.example.']",
        "hosts: ['*.*.tracker.example']",
        "hosts: ['a.*.tracker.example']",
        "hosts: ['*tracker.example']",
    ] {
        let error = first_error(Kind::Site, &wildcard_with_hosts(hosts));
        assert_eq!(error.field, "hosts[0]", "{hosts}");
    }
}

#[test]
fn profiles_may_not_claim_overlapping_hosts() {
    let site = |hosts: &str| wildcard_with_hosts(&format!("hosts: [{hosts}]"));
    let other = |hosts: &str| {
        site(hosts)
            .replace("browse", "issues")
            .replace("{subdomain}/{issue}", "{issue}")
    };
    // Wildcard and exact host that the wildcard covers, either order.
    for (first, second) in [
        ("'*.tracker.example'", "acme.tracker.example"),
        ("acme.tracker.example", "'*.tracker.example'"),
        ("'*.tracker.example'", "'*.tracker.example'"),
    ] {
        let errors =
            load(&[(Kind::Site, &other(first)), (Kind::Site, &other(second))]).unwrap_err();
        assert!(
            errors.iter().any(|error| error.field == "hosts"),
            "{first} {second}"
        );
    }
    // Inside one profile as well.
    let error = first_error(
        Kind::Site,
        &site("'*.tracker.example', acme.tracker.example"),
    );
    assert_eq!(error.field, "hosts[1]");
    // No overlap: the bare suffix, another suffix, a deeper suffix.
    for second in [
        "tracker.example",
        "'*.other.example'",
        "'*.a.tracker.example'",
    ] {
        load(&[
            (Kind::Site, &site("'*.tracker.example'")),
            (Kind::Site, &other(second)),
        ])
        .unwrap();
    }
}

#[test]
fn a_pattern_may_not_name_a_group_subdomain_on_a_wildcard_site() {
    let text = WILDCARD.replace("(?P<issue>", "(?P<subdomain>x)?(?P<issue>");
    let error = first_error(Kind::Site, &text);
    assert_eq!(error.field, "url.patterns[0]");
    // An exact host has no wildcard label, so the name is free.
    let text = text.replace("'*.tracker.example'", "tracker.example");
    assert!(load(&[(Kind::Site, &text)]).is_ok());
}

#[test]
fn the_wildcard_label_satisfies_the_entity_template_only_on_a_wildcard_site() {
    let text = WILDCARD.replace("'*.tracker.example'", "tracker.example");
    let error = first_error(Kind::Site, &text);
    assert_eq!(error.field, "entity.from");
}

#[test]
fn entity_fallback_applies_only_when_a_pattern_matched_without_the_field() {
    let text = "\
id: a
bundle_ids: [a]
category: x
title:
  patterns: ['^(?P<chat>keep)$', '^drop$']
entity: { kind: chat, from: '{chat}', fallback: bucket }
examples:
  - {title: keep, expect: {chat: keep}}
  - {title: drop, expect: {}}
  - {title: other, expect: {}}
";
    let catalog = load(&[(Kind::App, text)]).unwrap();
    catalog.run_examples().unwrap();
    let app = catalog.app("a", "").unwrap();
    let entity = |title: &str| app.extract(title).entity;
    assert_eq!(
        entity("keep"),
        Some(Entity {
            kind: "chat".into(),
            id: "keep".into(),
        })
    );
    assert_eq!(
        entity("drop"),
        Some(Entity {
            kind: "chat".into(),
            id: "bucket".into(),
        })
    );
    assert_eq!(entity("other"), None);
}

#[test]
fn an_empty_entity_fallback_is_rejected() {
    let text = "\
id: a
bundle_ids: [a]
category: x
entity: { kind: chat, from: '{chat}', fallback: '' }
title:
  patterns: ['^(?P<chat>.+)$']
examples: [{title: a, expect: {chat: a}}]
";
    let error = first_error(Kind::App, text);
    assert_eq!(error.field, "entity.fallback");
    assert!(error.message.contains("must not be empty"), "{error}");
}

#[test]
fn unread_counts_are_not_part_of_a_chat_entity() {
    let catalog = load(&[
        (Kind::App, TELEGRAM),
        (Kind::App, SLACK),
        (Kind::App, WHATSAPP),
    ])
    .unwrap();
    catalog.run_examples().unwrap();

    let telegram = catalog.app("com.tdesktop.Telegram", "").unwrap();
    let id = |title: &str| telegram.extract(title).entity.map(|entity| entity.id);
    assert_eq!(id("harbor @ northwind (1)").as_deref(), Some("harbor"));
    assert_eq!(id("harbor @ northwind (99999)").as_deref(), Some("harbor"));
    assert_eq!(id("(4) harbor @ northwind (2)").as_deref(), Some("harbor"));
    assert_eq!(
        id("(12) Maps & Trails | West @ northwind (8)").as_deref(),
        Some("Maps & Trails | West")
    );
    assert_eq!(
        id("ada @ bob @ northwind (4)").as_deref(),
        Some("ada @ bob")
    );
    assert_ne!(id("harbor @ northwind (1)"), id("pier @ northwind (1)"));
    assert_eq!(id("pier"), None);
    assert_eq!(id("Telegram"), None);
    assert_eq!(id("harbor \u{2013} (7)"), None);

    let unknown = Some("Telegram, chat unknown".to_owned());
    for title in [
        "northwind (1)",
        "northwind (2)",
        "contoso (400)",
        "Telegram (9)",
    ] {
        let found = telegram.extract(title);
        assert!(found.matched, "{title}");
        assert!(found.fields.is_empty(), "{title}");
        assert_eq!(
            found.entity.map(|entity| entity.id),
            unknown.clone(),
            "{title}"
        );
    }

    let slack = catalog.app("com.tinyspeck.slackmacgap", "").unwrap();
    let slack_id = |title: &str| slack.extract(title).entity.map(|entity| entity.id);
    let general = Some("general@northwind".to_owned());
    for title in [
        "general (Channel) - northwind - Slack",
        "! general (Channel) - northwind - Slack",
        "* general (Channel) - northwind - Slack",
        "(4) general (Channel) - northwind - Slack",
        "general (Channel) - northwind - 3 new items - Slack",
        "general (Channel) - northwind - 1 new item - Slack",
        "general (Channel) - northwind - Slack (99)",
        "! (2) general (Channel) - northwind - 12 new items - Slack (4)",
    ] {
        assert_eq!(slack_id(title), general.clone(), "{title}");
    }
    assert_eq!(slack_id("Slack"), None);
    assert_eq!(slack_id("Hello - Slack"), None);
    assert_eq!(
        slack_id("Mina Example (DM) - northwind - Slack").as_deref(),
        Some("Mina Example@northwind")
    );

    let whatsapp = catalog.app("net.whatsapp.WhatsApp", "").unwrap();
    let whatsapp_id = |title: &str| whatsapp.extract(title).entity.map(|entity| entity.id);
    let app_name = Some("WhatsApp".to_owned());
    for title in [
        "WhatsApp",
        "(3) WhatsApp",
        "WhatsApp (1239756)",
        "(3) WhatsApp (4)",
    ] {
        assert_eq!(whatsapp_id(title), app_name.clone(), "{title}");
    }
    assert_eq!(
        whatsapp_id("harbor lights (2)").as_deref(),
        Some("harbor lights")
    );
    assert_eq!(
        whatsapp_id("(2) harbor lights").as_deref(),
        Some("harbor lights")
    );
    assert_eq!(whatsapp_id("(5)"), None);
}

#[test]
fn oversized_input_yields_nothing() {
    let catalog = load(&[(Kind::App, VSCODE)]).unwrap();
    let title = format!("{} — demo", "a".repeat(MAX_INPUT_BYTES));
    let found = catalog
        .app("com.microsoft.VSCode", "")
        .unwrap()
        .extract(&title);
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

    // `expect: {}` says that no field is extracted, not that nothing was tried.
    let empty = long.replace(
        "expect: { file: 'README.md', workspace: 'shop' }",
        "expect: {}",
    );
    let failures = load(&[(Kind::App, &empty)])
        .unwrap()
        .run_examples()
        .unwrap_err();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].too_long);
}

const CURSOR: &str = include_str!("../../../catalog/apps/cursor.yaml");
const TODESKTOP: &str = "com.todesktop.230313mzl4w4u92";

/// The 1-based number of the first line of `text` that starts with `prefix`,
/// so assertions on a real profile survive edits to its comments.
fn line_of(text: &str, prefix: &str) -> usize {
    text.lines()
        .position(|line| line.starts_with(prefix))
        .unwrap_or_else(|| panic!("no line starts with {prefix:?}"))
        + 1
}

#[test]
fn an_app_name_tells_apps_with_one_bundle_id_apart() {
    let catalog = load(&[(Kind::App, VSCODE), (Kind::App, CURSOR)]).unwrap();
    catalog.run_examples().unwrap();
    let cursor = catalog.app(TODESKTOP, "Cursor").unwrap();
    assert_eq!(cursor.id(), "cursor");
    assert_eq!(cursor.app_names(), ["Cursor"]);
    assert_eq!(cursor.family(), Some("vscode"));
    assert_eq!(cursor.bundle_ids(), [TODESKTOP]);
    assert_eq!(
        cursor.extract("a.rs — demo").entity,
        Some(Entity {
            kind: "workspace".into(),
            id: "demo".into()
        })
    );
    // Same bundle id, another application, an empty name, another case.
    for name in ["Grok Build", "", "cursor", "Cursor "] {
        assert!(catalog.app(TODESKTOP, name).is_none(), "{name:?}");
    }
    // The base does not inherit the names, and Cursor does not take its bundle ids.
    assert!(
        catalog
            .app("com.microsoft.VSCode", "Cursor")
            .is_some_and(|a| a.id() == "vscode")
    );
    assert!(
        catalog
            .app("com.microsoft.VSCode", "")
            .is_some_and(|a| a.app_names().is_empty())
    );
}

#[test]
fn a_shared_bundle_id_is_rejected_without_app_names() {
    let text = CURSOR.replace("app_names: [Cursor]\n", "").replace(
        "  - app_name: 'Grok Build'\n    title: 'parser.rs — orchard'\n",
        "",
    );
    let error = load(&[(Kind::App, VSCODE), (Kind::App, &text)])
        .unwrap_err()
        .remove(0);
    assert_eq!(error.field, "app_names", "{error}");
    assert_eq!(error.line, line_of(&text, "bundle_ids:"));
}

#[test]
fn profiles_share_a_bundle_id_only_with_distinct_app_names() {
    let other = |names: &str| {
        CURSOR
            .replace("id: cursor", "id: other")
            .replace("app_names: [Cursor]", &format!("app_names: [{names}]"))
            .replace("app_name: 'Grok Build'", "app_name: 'Cursor'")
    };
    let both = load(&[
        (Kind::App, VSCODE),
        (Kind::App, CURSOR),
        (Kind::App, &other("'Grok Build'")),
    ])
    .unwrap();
    assert_eq!(both.app(TODESKTOP, "Grok Build").unwrap().id(), "other");
    assert_eq!(both.app(TODESKTOP, "Cursor").unwrap().id(), "cursor");

    // A name in both profiles.
    let errors = load(&[
        (Kind::App, VSCODE),
        (Kind::App, CURSOR),
        (Kind::App, &other("Cursor")),
    ])
    .unwrap_err();
    assert_eq!(errors.len(), 1);
    assert_eq!(
        (errors[0].file.as_str(), errors[0].field.as_str()),
        ("2.yaml", "bundle_ids")
    );

    // A profile without names next to one with names, on a bundle id that
    // is not ToDesktop's.
    let plain = FORK.replace("com.vscodium", "x.shared");
    let named = FORK
        .replace("com.vscodium", "x.shared")
        .replace("id: vscodium", "id: named")
        .replace("bundle_ids", "app_names: [N]\nbundle_ids");
    for files in [[&plain, &named], [&named, &plain]] {
        let errors = load(&[
            (Kind::App, VSCODE),
            (Kind::App, files[0]),
            (Kind::App, files[1]),
        ])
        .unwrap_err();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].field, "bundle_ids");
    }

    // A rejected profile does not take names from a later one.
    let shared = |id: &str, names: &str| {
        FORK.replace("com.vscodium", "x.shared")
            .replace("id: vscodium", &format!("id: {id}"))
            .replace("bundle_ids", &format!("app_names: [{names}]\nbundle_ids"))
    };
    let errors = load(&[
        (Kind::App, VSCODE),
        (Kind::App, &shared("a", "NA")),
        (Kind::App, &shared("b", "NA, NB")),
        (Kind::App, &shared("c", "NB")),
    ])
    .unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(
        (errors[0].file.as_str(), errors[0].field.as_str()),
        ("2.yaml", "bundle_ids")
    );
}

#[test]
fn a_negative_example_fails_when_the_name_selects_the_profile() {
    let broken = CURSOR.replace("app_name: 'Grok Build'", "app_name: 'Cursor'");
    let failures = load(&[(Kind::App, VSCODE), (Kind::App, &broken)])
        .unwrap()
        .run_examples()
        .unwrap_err();
    assert_eq!(failures.len(), 1);
    assert_eq!(
        failures[0].to_string(),
        format!(
            "1.yaml:{}: examples[3] does not match\n  \
             input:           \"parser.rs — orchard\"\n  \
             the application name \"Cursor\" selects the profile, but must not",
            line_of(&broken, "  - app_name: 'Cursor'")
        )
    );
}

#[test]
fn a_teams_chat_and_a_mail_thread_keep_one_entity_as_the_title_changes() {
    let catalog = load(&[(Kind::App, TEAMS), (Kind::App, MAIL)]).unwrap();
    catalog.run_examples().unwrap();

    let teams = catalog.app("com.microsoft.teams2", "").unwrap();
    let chat = |title: &str| teams.extract(title).entity;
    let mina = Some(Entity {
        kind: "conversation".into(),
        id: "Mina Example".into(),
    });
    assert_eq!(chat("Chat | Mina Example | Microsoft Teams"), mina);
    assert_eq!(
        chat("(7) Chat | Mina Example | northwind | Microsoft Teams"),
        mina
    );
    assert_ne!(chat("Chat | Pier | Microsoft Teams"), mina);
    assert_eq!(chat("Calendar | northwind | Microsoft Teams"), None);
    assert_eq!(chat("Microsoft Teams"), None);

    let mail = catalog.app("com.apple.mail", "").unwrap();
    let thread = |title: &str| mail.extract(title).entity.map(|entity| entity.id);
    let report = Some("Quarterly harbor report".to_owned());
    assert_eq!(thread("Quarterly harbor report"), report);
    assert_eq!(thread("RE: Quarterly harbor report"), report);
    assert_eq!(thread("Fwd: Re: Quarterly harbor report"), report);
    assert_ne!(thread("Quarterly harbor budget"), report);
    for title in [
        "Inbox",
        "Inbox \u{2013} northwind",
        "Sent (4 messages)",
        "New Message",
    ] {
        assert_eq!(thread(title), None, "{title}");
    }
}
