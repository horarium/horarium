mod support;

use std::path::PathBuf;

use horarium_catalog::{Kind, Source};
use horarium_collector_api::{
    Catalog, Exclusions, Input, PresenceState, PrivacyFilter, ReportedState, Snapshot, Url,
};
use proptest::prelude::*;
use support::{run, snapshot};

fn filter() -> PrivacyFilter {
    let site = "hosts: [search.example.com]\ncategory: search\nurl:\n  keep_query: [q]\n\
                examples:\n  - url: https://search.example.com/\n    expect: {}\n";
    let catalog = Catalog::load(&[Source {
        kind: Kind::Site,
        path: "search.yaml",
        text: site,
    }])
    .expect("valid profile");
    let mut exclusions = Exclusions::built_in();
    exclusions.extend(
        Exclusions::parse(
            "user.yaml",
            "bundle_ids: [com.example.diary]\nhosts: [bank.example]\n",
        )
        .expect("valid list"),
    );
    PrivacyFilter::new(catalog, exclusions)
}

fn page(url: &str) -> Snapshot {
    Snapshot {
        url: Some(Url::parse(url).expect("valid")),
        method_field: None,
        ..snapshot(0, "a page")
    }
}

fn app(bundle_id: &str) -> Snapshot {
    let mut s = snapshot(0, "a window");
    bundle_id.clone_into(&mut s.app.bundle_id);
    s
}

fn kept(s: Snapshot) -> Snapshot {
    match filter().apply(s.into()) {
        Input::Snapshot(s) => *s,
        gap @ Input::Gap { .. } => panic!("withheld: {gap:?}"),
    }
}

fn with_field(text: &str) -> Snapshot {
    Snapshot {
        method_field: Some(text.to_owned()),
        ..snapshot(0, "a session")
    }
}

#[test]
fn a_method_field_is_kept_like_a_title() {
    let kept = kept(with_field("a project"));
    assert_eq!(kept.method_field.as_deref(), Some("a project"));
}

#[test]
fn an_excluded_host_in_a_method_field_withholds_the_snapshot() {
    for text in ["bank.example/statement", "see https://login.bank.example/"] {
        let case = with_field(text);
        let expected = Input::Gap {
            at: case.at.clone(),
            mono: case.mono,
            idle_for: case.idle_for,
        };
        assert_eq!(filter().apply(case.into()), expected, "{text}");
    }
}

#[test]
fn a_method_field_is_not_kept_for_a_window_that_is_private_or_excluded() {
    let private = Snapshot {
        private: true,
        ..with_field("a project")
    };
    let mut excluded = with_field("a project");
    excluded.app.bundle_id = "com.example.diary".to_owned();
    for case in [private, excluded] {
        assert!(matches!(filter().apply(case.into()), Input::Gap { .. }));
    }
}

#[test]
fn a_locked_session_keeps_no_method_field() {
    let locked = Snapshot {
        state: ReportedState::Locked,
        ..with_field("a project")
    };
    let Input::Snapshot(out) = filter().apply(locked.into()) else {
        panic!("a locked snapshot passes on");
    };
    assert_eq!(out.method_field, None);
}

#[test]
fn withheld_snapshots_become_gaps_at_their_own_time() {
    let title = |title: &str| snapshot(0, title);
    let document = |text: &str| Snapshot {
        document: Some(PathBuf::from(text)),
        ..snapshot(0, "a page")
    };
    let cases = [
        app("com.example.diary"),
        app("com.1password.1password"),
        app("com.apple.passwords"),
        Snapshot {
            private: true,
            ..snapshot(0, "a window")
        },
        page("https://bank.example/account"),
        page("https://login.bank.example/"),
        page("https://BANK.example./"),
        page("view-source:https://bank.example/"),
        page("blob:https://bank.example/0000"),
        page("view-source:blob:https://bank.example/0000"),
        document("https://bank.example/statement"),
        document("view-source:https://bank.example/"),
        document("blob:https://bank.example/0000"),
        document("filesystem:https://bank.example/temporary/a"),
        document("view-source:blob:https://bank.example/0000"),
        title("bank.example/statement?id=1"),
        title("Loading (https://login.bank.example/)"),
        title("bank.example/login?token=1&next=https://x.example.org/"),
        title("https://bank.example/?next=javascript:x"),
        title("(https://bank.example)"),
        title("https://bank.example, loading"),
        title("\"https://bank.example\""),
        title("<https://bank.example>"),
        title("URL:bank.example/a"),
        title("Page—bank.example/a"),
        title("[bank.example/statement?id=1]"),
        title("[1password.com/vault]"),
        title("see...bank.example/a"),
        title("https://a.example.com/x,https://bank.example/acct"),
        title("view-source:https://bank.example/"),
        title("bank.example?session"),
        title("Statement (login.bank.example#/accounts)"),
        page(
            "view-source:view-source:view-source:view-source:view-source:view-source:view-source:view-source:view-source:https://docs.example.com/",
        ),
    ];
    for case in cases {
        let expected = Input::Gap {
            at: case.at.clone(),
            mono: case.mono,
            idle_for: case.idle_for,
        };
        assert_eq!(filter().apply(case.clone().into()), expected, "{case:?}");
    }
}

#[test]
fn what_only_resembles_an_excluded_site_is_kept() {
    for url in ["https://notbank.example/", "https://bank.example.org/"] {
        assert_eq!(kept(page(url)).url.expect("kept").as_str(), url);
    }
    let mention = "Mail from bank.example about fees";
    assert_eq!(
        kept(snapshot(0, mention)).window_title.as_deref(),
        Some(mention)
    );
}

/// Every opaque scheme `document_address` knows as an address without `//`.
/// The wrappers `view-source`, `blob` and `filesystem` are looked through
/// instead of being reduced to the scheme, so they are not listed here.
#[test]
fn documents_with_a_known_opaque_scheme_are_reduced_to_the_scheme() {
    for scheme in [
        "data",
        "javascript",
        "about",
        "mailto",
        "tel",
        "sms",
        "facetime",
        "facetime-audio",
        "callto",
        "magnet",
        "news",
        "urn",
        "geo",
        "sip",
        "sips",
        "xmpp",
        "bitcoin",
    ] {
        let s = Snapshot {
            document: Some(PathBuf::from(format!("{scheme}:secret-part"))),
            ..snapshot(0, "a page")
        };
        assert_eq!(
            kept(s).document,
            Some(PathBuf::from(format!("{scheme}:"))),
            "{scheme}"
        );
    }
}

#[test]
fn addresses_keep_only_what_may_be_stored() {
    let cases = [
        (
            "https://search.example.com/s?utm=1&q=cats#top",
            "https://search.example.com/s?q=cats",
        ),
        (
            "https://user:secret@docs.example.com/a?token=1#x",
            "https://docs.example.com/a",
        ),
        ("file:///tmp/report.html?x=1#y", "file:///tmp/report.html"),
        ("data:text/html,secret", "data:"),
        ("mailto:alice@example.com?subject=Pay", "mailto:"),
        ("tel:+15551234567", "tel:"),
        ("slack:open?team=T1&token=abc", "slack:"),
        ("ssh:user:password@host", "ssh:"),
        ("about:blank", "about:"),
        (
            " https://shop.example.com/a?token=1#x",
            "https://shop.example.com/a",
        ),
        ("javascript:alert('secret')", "javascript:"),
        (
            "chrome-extension://abcdef/page.html?s=1",
            "chrome-extension:",
        ),
    ];
    for (from, to) in cases {
        assert_eq!(kept(page(from)).url.expect("kept").as_str(), to, "{from}");
        let s = Snapshot {
            document: Some(PathBuf::from(from)),
            ..snapshot(0, "a page")
        };
        assert_eq!(kept(s).document, Some(PathBuf::from(to)), "{from}");
    }
    for path in [
        "/tmp/what? #1.txt",
        r"C:\Users\me\report?.txt",
        "D:/notes/plan#2.md",
        "report:final.pdf",
        "notes:2026/plan.md",
        // An opaque scheme that is not on the closed list is kept whole.
        "spotify:track:abc",
        "vk:user123",
    ] {
        let path = Some(PathBuf::from(path));
        let s = Snapshot {
            document: path.clone(),
            ..snapshot(0, "a file")
        };
        assert_eq!(kept(s).document, path);
    }
}

#[test]
fn addresses_in_titles_lose_queries_and_ordinary_text_does_not() {
    let cases = [
        (
            "https://docs.example.com/a?token=1#x - Browser",
            "https://docs.example.com/a - Browser",
        ),
        (
            "docs.example.com/reset?token=1 — Browser",
            "docs.example.com/reset — Browser",
        ),
        ("(localhost:3000/cb?code=1)", "(localhost:3000/cb"),
        ("example.com?session=1", "example.com"),
        ("user:pw@example.com/a", "example.com/a"),
        (
            "see ftp://user:pw@files.example.com/x",
            "see ftp://files.example.com/x",
        ),
        ("http://[::1]:8080/a?b=1", "http://[::1]:8080/a"),
        ("data:text/html,<p>secret words</p>", "data:"),
        ("javascript:send('secret') now", "javascript:"),
        (
            "example.com/a?token=1&redirect_uri=https://app.example.org/cb",
            "example.com/a",
        ),
        (
            "https://a.example.com/cb?token=1&next=javascript:void(0)",
            "https://a.example.com/cb",
        ),
        ("URL:docs.example.com/r?token=1", "URL:docs.example.com/r"),
        (
            "Reset—docs.example.com/r?token=1",
            "Reset—docs.example.com/r",
        ),
        ("my_app.example.com/r?token=1", "my_app.example.com/r"),
        ("(user:pw@example.com/a)", "(example.com/a)"),
        ("[cafe.io/reset?token=1]", "[cafe.io/reset"),
        ("[face.com/reset?token=1]", "[face.com/reset"),
        ("...example.com/a?token=1", "...example.com/a"),
        ("cafe\u{301}.example/a?token=1", "cafe\u{301}.example/a"),
    ];
    for (from, to) in cases {
        let title = kept(snapshot(0, from)).window_title;
        assert_eq!(title.as_deref(), Some(to), "{from}");
    }
    for same in [
        "main.rs#L10 — C# and/or What?",
        "src/main.rs?  Data: 1, 2",
        "report.pdf? maybe",
        "#general | Chat",
        "metadata:x,y",
        "node.js/C# tips",
        "JavaScript:The Good Parts",
        "~/conf.d/todo#1.md ./a.d/b#2 /etc/x.d/c#3",
        "[draft] [a.b] notes",
        "example.com/why?",
        "a  =  b\t?x=1",
    ] {
        let title = kept(snapshot(0, same)).window_title;
        assert_eq!(title.as_deref(), Some(same));
    }
}

#[test]
fn a_locked_session_stays_recorded_without_its_window() {
    let s = Snapshot {
        state: ReportedState::Locked,
        url: Some(Url::parse("https://bank.example/").expect("valid")),
        method_field: None,
        ..app("com.1password.1password")
    };
    let s = kept(s);
    assert_eq!((s.window_title, s.document, s.url), (None, None, None));
    assert_eq!((s.app.bundle_id.as_str(), s.app.name.as_str()), ("", ""));
}

/// A title that reads as a `data:` address still names the excluded host.
#[test]
fn an_excluded_host_after_a_word_and_a_colon_is_withheld() {
    for title in [
        "data:1password.com/a?t=SECRET,",
        "data:1password.com/a?t=SECRET",
        "data:1password.com,",
        "javascript:1password.com/a?t=SECRET",
        "see:1password.com",
        "(see:login.bank.example), loading",
        "data:text/html,x https://bank.example/",
        "javascript:void(0) bank.example/a",
    ] {
        let input = filter().apply(snapshot(0, title).into());
        assert!(matches!(input, Input::Gap { .. }), "{title}: {input:?}");
    }
    for (from, to) in [
        ("data:docs.example.com/a?t=SECRET,", "data:"),
        ("see:docs.example.com/a?t=SECRET,", "see:docs.example.com/a"),
        ("see:docs.example.com", "see:docs.example.com"),
    ] {
        let title = kept(snapshot(0, from)).window_title;
        assert_eq!(title.as_deref(), Some(to), "{from}");
    }
}

/// What one random snapshot is, and whether it has to be withheld.
#[derive(Clone, Copy, Debug)]
enum Case {
    Plain,
    App,
    Host,
    Subdomain,
    Private,
    DocumentHost,
    TitleHost,
}

fn case() -> impl Strategy<Value = Case> {
    use Case::{App, DocumentHost, Host, Plain, Private, Subdomain, TitleHost};
    prop_oneof![
        4 => Just(Plain),
        1 => Just(App),
        1 => Just(Host),
        1 => Just(Subdomain),
        1 => Just(Private),
        1 => Just(DocumentHost),
        1 => Just(TitleHost),
    ]
}

/// Every withheld text holds this marker, and no other text does.
const MARKER: &str = "hidden";

/// An excluded bundle identifier and host, as listed.
#[derive(Clone, Debug)]
struct Listed {
    app: String,
    host: String,
}

fn listed() -> impl Strategy<Value = Listed> {
    ("[a-z]{1,8}", "[a-z0-9]{1,8}(\\.[a-z]{1,5}){0,2}").prop_map(|(app, host)| Listed {
        app: format!("com.{app}.vault"),
        host: format!("{host}.test"),
    })
}

fn build(at: u64, case: Case, name: &str, listed: &Listed) -> Snapshot {
    let Listed { app, host } = listed;
    let mut s = snapshot(at, &format!("{MARKER}-{name}"));
    s.document = Some(PathBuf::from(format!("/{MARKER}/{name}")));
    s.url = Some(Url::parse(&format!("https://docs.example.com/{MARKER}/{name}")).expect("valid"));
    let url = |text: String| Some(Url::parse(&text).expect("valid"));
    match case {
        Case::Plain => {
            s.window_title = Some(format!("docs.example.com/{name}?k={MARKER}"));
            s.document = Some(PathBuf::from(format!("/open/{name}")));
            s.url = url(format!(
                "https://docs.example.com/{name}?k={MARKER}#{MARKER}"
            ));
        }
        Case::App => s.app.bundle_id = app.to_ascii_uppercase(),
        Case::Private => s.private = true,
        Case::Host => s.url = url(format!("https://{}/{MARKER}", host.to_ascii_uppercase())),
        Case::Subdomain => s.url = url(format!("https://{name}.{host}./{MARKER}")),
        Case::DocumentHost => {
            s.url = None;
            s.document = Some(PathBuf::from(format!("https://{host}/{MARKER}")));
        }
        Case::TitleHost => {
            s.url = None;
            s.window_title = Some(format!("{MARKER} ({name}.{host}/{name})"));
        }
    }
    s
}

proptest! {
    #[test]
    fn nothing_excluded_reaches_the_coalescer_output(
        listed in listed(),
        events in prop::collection::vec((case(), "[a-f]{1,3}", 1..20u64), 0..60),
    ) {
        let list = format!("bundle_ids: [\"{}\"]\nhosts: [\"{}\"]\n", listed.app, listed.host);
        let exclusions = Exclusions::parse("random.yaml", &list).expect("valid list");
        let filter = PrivacyFilter::new(Catalog::default(), exclusions);
        let mut now = 0;
        let mut withheld = Vec::new();
        let inputs: Vec<Input> = events
            .iter()
            .map(|(case, name, step)| {
                let at = now;
                now += step;
                if !matches!(case, Case::Plain) {
                    withheld.push((at, now));
                }
                filter.apply(build(at, *case, name, &listed).into())
            })
            .collect();
        let spans = run(inputs);
        for raw in &spans {
            let text = format!("{:?}", raw.content).to_ascii_lowercase();
            prop_assert!(!text.contains(MARKER) && !text.contains(&listed.host), "{}", text);
            prop_assert_eq!(raw.state, PresenceState::Active);
            let start = support::offset(raw.span.start().instant());
            let end = support::offset(raw.span.end());
            for (from, to) in &withheld {
                let from = i64::try_from(*from).expect("small");
                let to = i64::try_from(*to).expect("small");
                prop_assert!(end <= from || start >= to, "{}..{} covers {}..{}", start, end, from, to);
            }
        }
    }
}

proptest! {
    // `PROPTEST_CASES` can raise the count, not lower it. The limit on rejected
    // cases grows with it.
    #![proptest_config({
        let cases = ProptestConfig::default().cases.max(4000);
        ProptestConfig {
            max_global_rejects: cases,
            ..ProptestConfig::with_cases(cases)
        }
    })]

    /// Whatever stands in front of an address in a title, its query goes, and
    /// an excluded host is still seen.
    #[test]
    fn punctuation_around_a_title_address_changes_nothing(
        before in "([\\[\\]()<>{}\"'.,;:|=*!?#@&+_ —…«»-]|Page |URL:|a:|data|data:|javascript:|\\[a){0,5}",
        scheme in prop_oneof![Just(""), Just("https://"), Just("https://u:p@")],
        host in prop_oneof![Just("cafe.io"), Just("face.com"), Just("1password.com"), Just("docs.example.com")],
        tail in prop_oneof![Just("/a?t=SECRET"), Just("/?t=SECRET"), Just("?t=SECRET"), Just("/a#SECRET")],
        after in "[\\])>\"',.;]{0,2}",
    ) {
        // A letter glued to a host, even over `_` or `.`, makes another name.
        let glued = scheme.is_empty()
            && before
                .trim_end_matches(['.', '-', '_'])
                .ends_with(|c: char| c.is_alphanumeric())
            && before.ends_with(|c: char| c.is_alphanumeric() || ".-_".contains(c));
        prop_assume!(!glued);
        let title = format!("{before}{scheme}{host}{tail}{after}");
        match filter().apply(snapshot(0, &title).into()) {
            Input::Gap { .. } => prop_assert_eq!(host, "1password.com", "{}", title),
            Input::Snapshot(s) => {
                let clean = s.window_title.expect("kept");
                prop_assert_ne!(host, "1password.com", "{}", title);
                prop_assert!(!clean.contains("SECRET"), "{} -> {}", title, clean);
            }
        }
    }
}
