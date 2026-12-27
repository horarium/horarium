use std::collections::BTreeMap;

use regex::{Regex, RegexBuilder};
use url::Url;

/// A longer title, or a longer path and kept query of a URL, yields no fields.
/// Together with linear-time patterns and the limit on their number this bounds
/// the matching work one input can cause.
pub const MAX_INPUT_BYTES: usize = 8 * 1024;

/// The field that holds the label a wildcard host (`*.example.com`) matched.
pub(crate) const SUBDOMAIN: &str = "subdomain";

/// Limit for one compiled pattern, the `regex` size limit. Rules use it too.
pub const MAX_PATTERN_BYTES: usize = 1 << 20;

/// What a profile's entity points at, for example a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entity {
    pub kind: String,
    pub id: String,
}

/// The result of applying a profile to a title or URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extraction {
    /// The text the patterns saw: the title after stripping, or the path and
    /// allow-listed query of the URL. `None` when the input was longer than
    /// [`MAX_INPUT_BYTES`](crate::MAX_INPUT_BYTES) and no pattern ran.
    pub text: Option<String>,
    /// Whether any pattern matched.
    pub matched: bool,
    /// Non-empty named groups of the first pattern that matched.
    pub fields: BTreeMap<String, String>,
    /// Absent when a field the template needs was not extracted.
    pub entity: Option<Entity>,
}

pub(crate) fn compile(pattern: &str) -> Result<Regex, String> {
    RegexBuilder::new(pattern)
        .size_limit(MAX_PATTERN_BYTES)
        .build()
        .map_err(|error| format!("invalid pattern: {error}"))
}

#[derive(Debug, Clone)]
pub(crate) enum Part {
    Text(String),
    Field(String),
}

#[derive(Debug, Clone)]
pub(crate) struct EntityTemplate {
    pub kind: String,
    pub parts: Vec<Part>,
    /// Used when a pattern matched but [`render`](Self::render) could not,
    /// because a group `from` names was not captured. Absent when nothing
    /// matched: a title the profile does not recognize stays without an entity.
    pub fallback: Option<String>,
}

impl EntityTemplate {
    fn render(&self, fields: &BTreeMap<String, String>) -> Option<Entity> {
        let mut id = String::new();
        for part in &self.parts {
            match part {
                Part::Text(text) => id.push_str(text),
                Part::Field(name) => id.push_str(fields.get(name)?),
            }
        }
        Some(Entity {
            kind: self.kind.clone(),
            id,
        })
    }

    fn resolve(&self, matched: bool, fields: &BTreeMap<String, String>) -> Option<Entity> {
        self.render(fields).or_else(|| {
            let id = self.fallback.as_ref()?;
            matched.then(|| Entity {
                kind: self.kind.clone(),
                id: id.clone(),
            })
        })
    }

    pub(crate) fn field_names(&self) -> impl Iterator<Item = &str> {
        self.parts.iter().filter_map(|part| match part {
            Part::Field(name) => Some(name.as_str()),
            Part::Text(_) => None,
        })
    }
}

pub(crate) fn extract(
    strip: &[Regex],
    patterns: &[Regex],
    entity: Option<&EntityTemplate>,
    subdomain: Option<&str>,
    input: &str,
    extra: Option<(&str, &str)>,
) -> Extraction {
    let mut result = Extraction {
        text: None,
        matched: false,
        fields: BTreeMap::new(),
        entity: None,
    };
    if input.len() > MAX_INPUT_BYTES {
        return result;
    }
    let mut text = input.to_owned();
    for pattern in strip {
        // Only the first match: replacing every match is not linear in the
        // worst case (see the `regex` documentation on iterating matches).
        text = pattern.replace(&text, "").into_owned();
    }
    for pattern in patterns {
        let Some(captures) = pattern.captures(&text) else {
            continue;
        };
        result.matched = true;
        result.fields = pattern
            .capture_names()
            .flatten()
            .filter_map(|name| {
                let value = captures.name(name)?.as_str();
                (!value.is_empty()).then(|| (name.to_owned(), value.to_owned()))
            })
            .collect();
        // The label a wildcard host matched, so an entity can tell
        // organizations apart. Only when a pattern matched: an address the
        // profile does not recognize yields no fields at all.
        if let Some(label) = subdomain {
            result.fields.insert(SUBDOMAIN.to_owned(), label.to_owned());
        }
        break;
    }
    // Not a pattern group (the loader rejects a profile where it is), so it
    // replaces nothing. It is set after the match, so a title that no pattern
    // recognizes stays without fields.
    if let (true, Some((name, value))) = (result.matched, extra) {
        result.fields.insert(name.to_owned(), value.to_owned());
    }
    result.entity = entity.and_then(|template| template.resolve(result.matched, &result.fields));
    result.text = Some(text);
    result
}

/// `None` for anything but `http` and `https` with a host.
pub(crate) fn parse_web_url(input: &str) -> Option<Url> {
    let url = Url::parse(input).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some()).then_some(url)
}

/// Removes everything that must not be stored: credentials, the fragment, and
/// every query parameter not named in `keep`. Kept parameters are ordered as in
/// `keep`, so patterns can rely on it.
pub(crate) fn sanitize(mut url: Url, keep: &[String]) -> Url {
    let query = url.query().map(|query| {
        keep.iter()
            .flat_map(|name| {
                query
                    .split('&')
                    .filter(move |pair| pair.split_once('=').map_or(*pair, |(key, _)| key) == name)
            })
            .collect::<Vec<_>>()
            .join("&")
    });
    url.set_query(query.as_deref().filter(|query| !query.is_empty()));
    url.set_fragment(None);
    // Both fail only for URLs without a host, which `parse_web_url` rejects.
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url
}

/// The part of a sanitized URL that site patterns are matched against.
pub(crate) fn match_target(url: &Url) -> String {
    match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_owned(),
    }
}
