use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use regex::Regex;
use url::Url;

use crate::error::LoadError;
use crate::extract::{
    EntityTemplate, Extraction, Part, SUBDOMAIN, compile, extract, match_target, parse_web_url,
    sanitize,
};
use crate::yaml::{self, Node, Value};

/// Profiles are small; anything larger is a mistake.
const MAX_PROFILE_BYTES: usize = 64 * 1024;

/// Bundle ids with this prefix are made by `ToDesktop` for many applications.
const SHARED_BUNDLE_PREFIX: &str = "com.todesktop.";

/// The longest label a wildcard host may match (the DNS limit).
const MAX_LABEL_BYTES: usize = 63;

/// Limit for each list of patterns or query parameters.
const MAX_LIST_ITEMS: usize = 32;

/// Which directory a profile comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `catalog/apps/`
    App,
    /// `catalog/sites/`
    Site,
}

/// The text of one profile file.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    pub kind: Kind,
    /// Used in error messages only.
    pub path: &'a str,
    pub text: &'a str,
}

#[derive(Debug, Clone)]
pub(crate) struct Example {
    pub line: usize,
    pub input: String,
    /// What the profile's method read from the window, for the example.
    pub method_value: Option<String>,
    /// `None` for a negative example: another application with this name
    /// must not select the profile.
    pub expect: Option<BTreeMap<String, String>>,
    pub app_name: Option<String>,
}

/// The most levels `ancestor_levels` may name: the deepest tree seen in a web
/// view has about 70, and a larger value would only widen the search.
pub const MAX_ANCESTOR_LEVELS: u8 = 32;

/// The tallest strip `band` may name, in points: a header is near the top,
/// and a taller strip only makes the search longer.
pub const MAX_BAND: u16 = 1000;

/// The widest gap `max_gap` may name, in points: the field sits right beside
/// the text it follows, and a wider gap would reach unrelated controls.
pub const MAX_GAP: u8 = 64;

/// An extraction method that a profile names (ADR-0019). The profile only
/// names it and gives its parameters; the code is in the collector, and the
/// person turns it on for each application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Method {
    /// Reads a text from the Accessibility tree of the window, beside the
    /// header of the pane whose label is the window title.
    AxField {
        /// The name the text goes by in `entity.from` and in examples.
        field: String,
        /// How many levels above the title the pane that holds the header is.
        ancestor_levels: u8,
        /// The height of the strip at the top of the window that is searched,
        /// in points.
        band: u16,
        /// The widest space between the header text and the field, in points.
        max_gap: u8,
    },
}

impl Method {
    /// The name the text goes by.
    #[must_use]
    pub fn field(&self) -> &str {
        match self {
            Self::AxField { field, .. } => field,
        }
    }
}

/// An application profile with its family already applied.
#[derive(Debug)]
pub struct AppProfile {
    pub(crate) path: String,
    id: String,
    family: Option<String>,
    bundle_ids: Vec<String>,
    app_names: Vec<String>,
    category: String,
    strip: Vec<Regex>,
    patterns: Vec<Regex>,
    entity: Option<EntityTemplate>,
    method: Option<Method>,
    pub(crate) examples: Vec<Example>,
}

impl AppProfile {
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    #[must_use]
    pub fn family(&self) -> Option<&str> {
        self.family.as_deref()
    }

    #[must_use]
    pub fn bundle_ids(&self) -> &[String] {
        &self.bundle_ids
    }

    /// The application names the profile requires besides a bundle id; empty
    /// when the bundle ids identify the application on their own.
    #[must_use]
    pub fn app_names(&self) -> &[String] {
        &self.app_names
    }

    #[must_use]
    pub fn category(&self) -> &str {
        &self.category
    }

    #[must_use]
    pub fn extract(&self, title: &str) -> Extraction {
        self.extract_with(title, None)
    }

    /// The method the profile names, if any. A family member does not inherit
    /// it: the person turns a method on for one application.
    #[must_use]
    pub fn method(&self) -> Option<&Method> {
        self.method.as_ref()
    }

    /// Like [`extract`](Self::extract), with the text that the profile's
    /// method read from the window. A non-empty `value` is a field of the
    /// result under the method's field name. A profile without a method
    /// ignores it.
    #[must_use]
    pub fn extract_with(&self, title: &str, value: Option<&str>) -> Extraction {
        let extra = self
            .method
            .as_ref()
            .zip(value.filter(|value| !value.is_empty()));
        extract(
            &self.strip,
            &self.patterns,
            self.entity.as_ref(),
            None,
            title,
            extra.map(|(method, value)| (method.field(), value)),
        )
    }
}

/// A website profile.
#[derive(Debug)]
pub struct SiteProfile {
    pub(crate) path: String,
    hosts: Vec<String>,
    category: String,
    patterns: Vec<Regex>,
    keep_query: Vec<String>,
    entity: Option<EntityTemplate>,
    pub(crate) examples: Vec<Example>,
}

impl SiteProfile {
    #[must_use]
    pub fn hosts(&self) -> &[String] {
        &self.hosts
    }

    #[must_use]
    pub fn category(&self) -> &str {
        &self.category
    }

    /// `None` when the address is not a web address of this site.
    #[must_use]
    pub fn extract(&self, url: &str) -> Option<Extraction> {
        let url = parse_web_url(url)?;
        let claim = self.claim(host_of(&url)?)?;
        Some(self.extract_parsed(url, &claim))
    }

    /// `None` when the profile does not claim the host.
    fn claim(&self, host: &str) -> Option<Claim> {
        self.hosts.iter().find_map(|known| claim(known, host))
    }

    fn extract_parsed(&self, url: Url, claim: &Claim) -> Extraction {
        let label = match claim {
            Claim::Exact => None,
            Claim::Label(label) => Some(label.as_str()),
        };
        let target = match_target(&sanitize(url, &self.keep_query));
        extract(
            &[],
            &self.patterns,
            self.entity.as_ref(),
            label,
            &target,
            None,
        )
    }
}

/// How a site host entry claims a host.
enum Claim {
    Exact,
    /// A wildcard entry matched this label.
    Label(String),
}

/// Whether the site `pattern` claims `host`; if so, the label a wildcard
/// matched. `*.example.com` claims exactly one label before the suffix: not
/// the bare `example.com`, not `a.b.example.com`.
fn claim(pattern: &str, host: &str) -> Option<Claim> {
    let Some(suffix) = pattern.strip_prefix("*.") else {
        return (pattern == host).then_some(Claim::Exact);
    };
    let label = host.strip_suffix(suffix)?.strip_suffix('.')?;
    // The label ends up in an entity id: DNS allows 63 bytes at most, so a
    // longer one is not a customer name.
    (!label.is_empty() && label.len() <= MAX_LABEL_BYTES && !label.contains('.'))
        .then(|| Claim::Label(label.to_owned()))
}

/// Whether two site host entries could claim the same host.
fn overlap(a: &str, b: &str) -> bool {
    match (a.starts_with("*."), b.starts_with("*.")) {
        (false, false) | (true, true) => a == b,
        (true, false) => claim(a, b).is_some(),
        (false, true) => claim(b, a).is_some(),
    }
}

/// A fully qualified name with a trailing dot is the same site.
fn host_of(url: &Url) -> Option<&str> {
    url.host_str().map(|host| host.trim_end_matches('.'))
}

/// All loaded profiles.
#[derive(Debug, Default)]
pub struct Catalog {
    pub(crate) apps: Vec<AppProfile>,
    pub(crate) sites: Vec<SiteProfile>,
}

impl Catalog {
    /// Validates the profiles and resolves families.
    ///
    /// This does not run the examples; see [`Catalog::run_examples`].
    ///
    /// # Errors
    ///
    /// Returns every rejected file with the first problem found in it.
    pub fn load(sources: &[Source<'_>]) -> Result<Self, Vec<LoadError>> {
        let mut errors = Vec::new();
        let mut apps = Vec::new();
        let mut catalog = Self::default();
        for source in sources {
            let result = match source.kind {
                Kind::App => read_app(source).map(|app| apps.push(app)),
                Kind::Site => read_site(source).map(|(site, lines)| {
                    let mut duplicate = false;
                    for (host, line) in site.hosts.iter().zip(lines) {
                        if catalog
                            .sites
                            .iter()
                            .any(|other| other.hosts.iter().any(|known| overlap(known, host)))
                        {
                            duplicate = true;
                            errors.push(error(
                                source.path,
                                line,
                                "hosts",
                                format!("host `{host}` overlaps a host of another profile"),
                            ));
                        }
                    }
                    // A host belongs to one profile, even in a catalog that
                    // is about to be rejected.
                    if !duplicate {
                        catalog.sites.push(site);
                    }
                }),
            };
            if let Err(problem) = result {
                errors.push(problem);
            }
        }
        catalog.resolve_apps(&apps, &mut errors);
        if errors.is_empty() {
            Ok(catalog)
        } else {
            Err(errors)
        }
    }

    fn resolve_apps(&mut self, apps: &[RawApp], errors: &mut Vec<LoadError>) {
        let mut by_id: BTreeMap<&str, &RawApp> = BTreeMap::new();
        // Bundle id -> the profiles that already use it, as indexes.
        let mut bundles: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        // Indexes of profiles that reuse an id or a (bundle id, app name)
        // pair: they are not resolved, so an id and a pair each belong to one
        // profile.
        let mut duplicates = BTreeSet::new();
        for (index, app) in apps.iter().enumerate() {
            if by_id.contains_key(app.id.as_str()) {
                duplicates.insert(index);
                errors.push(error(
                    &app.path,
                    app.id_line,
                    "id",
                    format!("id `{}` is already used", app.id),
                ));
            } else {
                by_id.insert(&app.id, app);
            }
            // One clash rejects the profile, so it reports a single
            // `bundle_ids` error, pointing at the first clashing id. Further
            // ids in the same list are not checked: they would only repeat
            // that the profile is out. A rejected profile still claims no
            // bundle id (below).
            for (bundle, line) in &app.bundle_ids {
                let users = bundles.get(bundle.as_str()).map_or(&[][..], Vec::as_slice);
                // Two profiles may share a bundle id only when each requires
                // application names and no name is in both.
                let clash = users.iter().any(|&other| {
                    let other = &apps[other];
                    app.app_names.is_empty()
                        || other.app_names.is_empty()
                        || app
                            .app_names
                            .iter()
                            .any(|(name, _)| other.app_names.iter().any(|(n, _)| n == name))
                });
                if clash {
                    duplicates.insert(index);
                    errors.push(error(
                        &app.path,
                        *line,
                        "bundle_ids",
                        format!("`{bundle}` already belongs to another profile"),
                    ));
                    break;
                }
            }
            // A rejected profile claims no bundle id, so it cannot make a
            // later compatible profile clash.
            if !duplicates.contains(&index) {
                for (bundle, _) in &app.bundle_ids {
                    bundles.entry(bundle).or_default().push(index);
                }
            }
        }
        for (index, app) in apps.iter().enumerate() {
            if duplicates.contains(&index) {
                continue;
            }
            match resolve(app, &by_id) {
                Ok(profile) => self.apps.push(profile),
                Err(problem) => errors.push(problem),
            }
        }
    }

    #[must_use]
    pub fn apps(&self) -> &[AppProfile] {
        &self.apps
    }

    #[must_use]
    pub fn sites(&self) -> &[SiteProfile] {
        &self.sites
    }

    /// The profile for a bundle id and the application's name.
    ///
    /// A profile with `app_names` applies only when `name` is one of them,
    /// compared exactly; an unknown or empty name selects none of them. Both
    /// come from the application, so both are untrusted: they are only
    /// compared.
    #[must_use]
    pub fn app(&self, bundle_id: &str, name: &str) -> Option<&AppProfile> {
        self.apps.iter().find(|app| {
            app.bundle_ids.iter().any(|known| known == bundle_id)
                && (app.app_names.is_empty() || app.app_names.iter().any(|known| known == name))
        })
    }

    /// The profile that claims a host name: an exact `hosts` entry, or a
    /// `*.suffix` entry with one label before the suffix. Other subdomains are
    /// not implied.
    #[must_use]
    pub fn site(&self, host: &str) -> Option<&SiteProfile> {
        self.sites.iter().find(|site| site.claim(host).is_some())
    }

    /// The form of an address that may be matched or stored: no credentials,
    /// no fragment, and no query parameters except those the site's profile
    /// lists in `url.keep_query`.
    ///
    /// Returns `None` for anything but `http` and `https`.
    #[must_use]
    pub fn sanitize_url(&self, url: &str) -> Option<Url> {
        let url = parse_web_url(url)?;
        let keep = host_of(&url)
            .and_then(|host| self.site(host))
            .map_or(&[][..], |site| &site.keep_query);
        Some(sanitize(url, keep))
    }

    /// Finds the site profile for an address and applies it.
    #[must_use]
    pub fn extract_url(&self, url: &str) -> Option<(&SiteProfile, Extraction)> {
        let url = parse_web_url(url)?;
        let host = host_of(&url)?;
        let (site, claim) = self
            .sites
            .iter()
            .find_map(|site| Some((site, site.claim(host)?)))?;
        Some((site, site.extract_parsed(url, &claim)))
    }
}

fn error(file: &str, line: usize, field: &str, message: impl Into<String>) -> LoadError {
    LoadError {
        file: file.to_owned(),
        line,
        field: field.to_owned(),
        message: message.into(),
    }
}

/// A node together with where it is, for error messages.
pub(crate) struct Field<'a> {
    pub(crate) file: &'a str,
    pub(crate) path: String,
    pub(crate) node: &'a Node,
}

impl<'a> Field<'a> {
    pub(crate) fn error(&self, message: impl Into<String>) -> LoadError {
        error(self.file, self.node.line, &self.path, message)
    }

    fn child(&self, name: &str, node: &'a Node) -> Self {
        let path = if self.path.is_empty() {
            name.to_owned()
        } else {
            format!("{}.{name}", self.path)
        };
        Self {
            file: self.file,
            path,
            node,
        }
    }

    fn entries(&self) -> Result<Vec<(&'a str, Self)>, LoadError> {
        let Value::Map(entries) = &self.node.value else {
            return Err(self.error("expected a mapping"));
        };
        Ok(entries
            .iter()
            .map(|(key, node)| (key.name.as_str(), self.child(&key.name, node)))
            .collect())
    }

    /// A mapping that may only have the given keys.
    pub(crate) fn map(&self, allowed: &[&str]) -> Result<Map<'a, '_>, LoadError> {
        let Value::Map(entries) = &self.node.value else {
            return Err(self.error("expected a mapping"));
        };
        for (key, node) in entries {
            if !allowed.contains(&key.name.as_str()) {
                let field = self.child(&key.name, node);
                return Err(error(
                    self.file,
                    key.line,
                    &field.path,
                    format!("unknown field; expected one of: {}", allowed.join(", ")),
                ));
            }
        }
        Ok(Map {
            field: self,
            entries,
        })
    }

    pub(crate) fn list(&self) -> Result<Vec<Self>, LoadError> {
        let Value::Seq(items) = &self.node.value else {
            return Err(self.error("expected a list"));
        };
        Ok(items
            .iter()
            .enumerate()
            .map(|(index, node)| Self {
                file: self.file,
                path: format!("{}[{index}]", self.path),
                node,
            })
            .collect())
    }

    fn non_empty_list(&self) -> Result<Vec<Self>, LoadError> {
        let items = self.list()?;
        if items.is_empty() {
            return Err(self.error("must not be empty"));
        }
        Ok(items)
    }

    fn short_list(&self) -> Result<Vec<Self>, LoadError> {
        let items = self.list()?;
        if items.len() > MAX_LIST_ITEMS {
            return Err(self.error(format!("more than {MAX_LIST_ITEMS} items")));
        }
        Ok(items)
    }

    pub(crate) fn string(&self) -> Result<&'a str, LoadError> {
        match &self.node.value {
            Value::Scalar { text, plain } if !(*plain && yaml::is_non_string(text)) => Ok(text),
            Value::Scalar { .. } => Err(self.error("expected a string; put the value in quotes")),
            _ => Err(self.error("expected a string")),
        }
    }

    /// A lowercase identifier: `[a-z0-9][a-z0-9_-]*`.
    fn name(&self) -> Result<String, LoadError> {
        let text = self.string()?;
        let word = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
        if text.starts_with(word) && text.chars().all(|c| word(c) || c == '_' || c == '-') {
            Ok(text.to_owned())
        } else {
            Err(self.error("use lowercase letters, digits, `-` and `_`"))
        }
    }

    fn patterns(&self) -> Result<Vec<Regex>, LoadError> {
        self.short_list()?
            .iter()
            .map(|item| compile(item.string()?).map_err(|message| item.error(message)))
            .collect()
    }
}

pub(crate) struct Map<'a, 'f> {
    field: &'f Field<'a>,
    entries: &'a [(yaml::Key, Node)],
}

impl<'a> Map<'a, '_> {
    pub(crate) fn get(&self, name: &str) -> Option<Field<'a>> {
        self.entries
            .iter()
            .find(|(key, _)| key.name == name)
            .map(|(_, node)| self.field.child(name, node))
    }

    fn require(&self, name: &str) -> Result<Field<'a>, LoadError> {
        self.get(name).ok_or_else(|| {
            let missing = self.field.child(name, self.field.node);
            missing.error("required field is missing")
        })
    }
}

pub(crate) fn read_root(source: &Source<'_>) -> Result<Node, LoadError> {
    if source.text.len() > MAX_PROFILE_BYTES {
        return Err(error(source.path, 1, "", "the profile is too large"));
    }
    yaml::parse(source.text).map_err(|(line, message)| error(source.path, line, "", message))
}

/// Returns the template and the line of its `from`, for [`check_entity`].
fn read_entity(field: &Field<'_>) -> Result<(EntityTemplate, usize), LoadError> {
    let map = field.map(&["kind", "from", "fallback"])?;
    let kind = map.require("kind")?;
    let kind = match kind.name()? {
        // The kind is the middle part of an entity key (ADR-0022).
        name if name.len() > 32 => return Err(kind.error("an entity kind is at most 32 bytes")),
        name => name,
    };
    let from = map.require("from")?;
    let mut parts = Vec::new();
    let mut rest = from.string()?;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('{') {
            let (name, tail) = after
                .split_once('}')
                .filter(|(name, _)| !name.is_empty() && !name.contains('{'))
                .ok_or_else(|| from.error("expected `{field}` placeholders"))?;
            parts.push(Part::Field(name.to_owned()));
            rest = tail;
        } else {
            let end = rest.find('{').unwrap_or(rest.len());
            let (text, tail) = rest.split_at(end);
            if text.contains('}') {
                return Err(from.error("expected `{field}` placeholders"));
            }
            parts.push(Part::Text(text.to_owned()));
            rest = tail;
        }
    }
    if !parts.iter().any(|part| matches!(part, Part::Field(_))) {
        return Err(from.error("needs at least one `{field}` placeholder"));
    }
    let fallback = match map.get("fallback") {
        Some(value) => {
            let text = value.string()?;
            // A blank id would be an entity no one can read or tell apart.
            if text.trim().is_empty() {
                return Err(value.error("must not be empty or blank"));
            }
            Some(text.to_owned())
        }
        None => None,
    };
    Ok((
        EntityTemplate {
            kind,
            parts,
            fallback,
        },
        from.node.line,
    ))
}

/// Every placeholder must be a named group of at least one pattern.
fn check_entity(
    entity: Option<&EntityTemplate>,
    patterns: &[Regex],
    provided: &[&str],
    file: &str,
    line: usize,
    inherited_by: Option<&str>,
) -> Result<(), LoadError> {
    let Some(entity) = entity else {
        return Ok(());
    };
    for name in entity.field_names() {
        let captured = provided.contains(&name)
            || patterns
                .iter()
                .any(|pattern| pattern.capture_names().flatten().any(|group| group == name));
        if !captured {
            return Err(error(
                file,
                line,
                "entity.from",
                match inherited_by {
                    None => format!("no pattern captures `{name}`"),
                    Some(id) => format!("no pattern of `{id}` captures `{name}`"),
                },
            ));
        }
    }
    Ok(())
}

/// `allowed` lists the keys an example may have. With `app_name` among
/// them, an example may have `app_name` and no `expect`: another application
/// with that name must not select the profile.
fn read_examples(
    field: &Field<'_>,
    input_key: &str,
    allowed: &[&str],
) -> Result<Vec<Example>, LoadError> {
    field
        .non_empty_list()?
        .iter()
        .map(|item| {
            let map = item.map(allowed)?;
            let input = map.require(input_key)?.string()?.to_owned();
            let method_value = map
                .get("method_value")
                .map(|value| value.string().map(str::to_owned))
                .transpose()?;
            let app_name = map.get("app_name");
            if let (Some(name), Some(_)) = (&app_name, &method_value) {
                return Err(name.error("an example with `app_name` must not have `method_value`"));
            }
            let expect = match (map.get("expect"), &app_name) {
                (Some(_), Some(name)) => {
                    return Err(name.error("an example with `app_name` must not have `expect`"));
                }
                (Some(expect), None) => Some(
                    expect
                        .entries()?
                        .into_iter()
                        .map(|(name, value)| Ok((name.to_owned(), value.string()?.to_owned())))
                        .collect::<Result<_, LoadError>>()?,
                ),
                (None, Some(_)) => None,
                (None, None) => {
                    return Err(error(
                        item.file,
                        item.node.line,
                        &format!("{}.expect", item.path),
                        "required field is missing",
                    ));
                }
            };
            let app_name = app_name
                .map(|field| {
                    let name = field.string()?;
                    check_app_name(&field, name)?;
                    Ok::<_, LoadError>(name.to_owned())
                })
                .transpose()?;
            Ok(Example {
                line: item.node.line,
                input,
                method_value,
                expect,
                app_name,
            })
        })
        .collect()
}

/// Not empty and no space, tab or line break at either end. The schema says
/// the same with an ASCII-only pattern, so the two cannot disagree on what
/// counts as whitespace.
fn check_app_name(field: &Field<'_>, name: &str) -> Result<(), LoadError> {
    let blank = |c: char| matches!(c, ' ' | '\t' | '\r' | '\n');
    if name.is_empty() || name.starts_with(blank) || name.ends_with(blank) {
        return Err(field.error("must not be empty or start or end with a space or line break"));
    }
    Ok(())
}

/// An app profile before its family is applied: `None` means "inherit".
struct RawApp {
    path: String,
    id: String,
    id_line: usize,
    family: Option<(String, usize)>,
    bundle_ids: Vec<(String, usize)>,
    app_names: Vec<(String, usize)>,
    category: Option<String>,
    strip: Option<Vec<Regex>>,
    patterns: Option<Vec<Regex>>,
    entity: Option<(EntityTemplate, usize)>,
    method: Option<(Method, usize)>,
    examples: Vec<Example>,
}

/// `method: { name: ax_field, field: project, ancestor_levels: '16', band: '64', max_gap: '16' }`.
/// The names are a closed set: a method is code, and the loader knows which.
fn read_method(field: &Field<'_>) -> Result<(Method, usize), LoadError> {
    let map = field.map(&["name", "field", "ancestor_levels", "band", "max_gap"])?;
    let name = map.require("name")?;
    if name.string()? != "ax_field" {
        return Err(name.error("unknown method; the known methods are: ax_field"));
    }
    let field_name = map.require("field")?.name()?;
    let ancestor_levels = quoted_number(&map.require("ancestor_levels")?, MAX_ANCESTOR_LEVELS)?;
    let band = quoted_number(&map.require("band")?, MAX_BAND)?;
    let max_gap = quoted_number(&map.require("max_gap")?, MAX_GAP)?;
    Ok((
        Method::AxField {
            field: field_name,
            ancestor_levels,
            band,
            max_gap,
        },
        field.node.line,
    ))
}

/// A whole number from 1 to `max`, quoted in the profile because the format
/// has no unquoted numbers (ADR-0009). Only plain ASCII digits without a
/// leading zero, as the schema has it: `'012'` and `'+12'` are refused.
fn quoted_number<N>(value: &Field<'_>, max: N) -> Result<N, LoadError>
where
    N: Copy + Into<u32> + TryFrom<u32> + fmt::Display,
{
    let text = value.string()?;
    let plain = !text.is_empty()
        && !text.starts_with('0')
        && text.bytes().all(|byte| byte.is_ascii_digit());
    plain
        .then(|| text.parse::<u32>().ok())
        .flatten()
        .filter(|number| (1..=max.into()).contains(number))
        .and_then(|number| N::try_from(number).ok())
        .ok_or_else(|| {
            value.error(format!(
                "expected a whole number from 1 to {max}, in quotes"
            ))
        })
}

fn read_app(source: &Source<'_>) -> Result<RawApp, LoadError> {
    let root = read_root(source)?;
    let root = Field {
        file: source.path,
        path: String::new(),
        node: &root,
    };
    let map = root.map(&[
        "id",
        "family",
        "bundle_ids",
        "app_names",
        "category",
        "title",
        "entity",
        "method",
        "examples",
    ])?;
    // First, so that a profile without examples says so.
    let examples = read_examples(
        &map.require("examples")?,
        "title",
        &["title", "expect", "app_name", "method_value"],
    )?;
    let id_field = map.require("id")?;
    let family = match map.get("family") {
        Some(field) => Some((field.name()?, field.node.line)),
        None => None,
    };
    let mut bundle_ids: Vec<(String, usize)> = Vec::new();
    for item in map.require("bundle_ids")?.non_empty_list()? {
        let bundle = item.string()?;
        if bundle_ids.iter().any(|(known, _)| known == bundle) {
            return Err(item.error("listed twice"));
        }
        bundle_ids.push((bundle.to_owned(), item.node.line));
    }
    let mut app_names: Vec<(String, usize)> = Vec::new();
    if let Some(names) = map.get("app_names") {
        for item in names.non_empty_list()? {
            let name = item.string()?;
            check_app_name(&item, name)?;
            if app_names.iter().any(|(known, _)| known == name) {
                return Err(item.error("listed twice"));
            }
            app_names.push((name.to_owned(), item.node.line));
        }
    }
    // Their bundle ids are assigned by the app builder, not the product, so
    // one id names several applications.
    if app_names.is_empty()
        && let Some((bundle, line)) = bundle_ids
            .iter()
            .find(|(bundle, _)| bundle.starts_with(SHARED_BUNDLE_PREFIX))
    {
        return Err(error(
            source.path,
            *line,
            "app_names",
            format!("`{bundle}` is shared by several applications: list their `app_names`"),
        ));
    }
    if app_names.is_empty()
        && let Some(example) = examples.iter().find(|example| example.app_name.is_some())
    {
        return Err(error(
            source.path,
            example.line,
            "examples",
            "`app_name` in an example needs `app_names` in the profile",
        ));
    }
    let category = map.get("category").map(|field| field.name()).transpose()?;
    let (mut strip, mut patterns) = (None, None);
    if let Some(title) = map.get("title") {
        let title = title.map(&["strip", "patterns"])?;
        strip = title.get("strip").map(|f| f.patterns()).transpose()?;
        patterns = title.get("patterns").map(|f| f.patterns()).transpose()?;
    }
    let entity = map.get("entity").map(|f| read_entity(&f)).transpose()?;
    let method = map.get("method").map(|f| read_method(&f)).transpose()?;
    // Consent is keyed by bundle id until the opt-in also carries the
    // application name, so a shared id would turn the method on for every
    // application that reports it (ADR-0019, ADR-0020).
    if let (Some((_, line)), false) = (&method, app_names.is_empty()) {
        return Err(error(
            source.path,
            *line,
            "method",
            "a profile with `app_names` must not name a `method`: consent is per bundle id until the opt-in also carries the application name",
        ));
    }
    Ok(RawApp {
        path: source.path.to_owned(),
        id: id_field.name()?,
        id_line: id_field.node.line,
        family,
        bundle_ids,
        app_names,
        category,
        strip,
        patterns,
        entity,
        method,
        examples,
    })
}

/// Applies the family: a member keeps what it declares and takes the rest from
/// the profile whose `id` is the family name. Identifiers and examples are
/// always the member's own.
fn resolve(app: &RawApp, by_id: &BTreeMap<&str, &RawApp>) -> Result<AppProfile, LoadError> {
    let base = match &app.family {
        Some((family, line)) if *family != app.id => {
            let fail = |message| Err(error(&app.path, *line, "family", message));
            match by_id.get(family.as_str()) {
                // The base may also be a profile that was rejected.
                None => return fail(format!("no valid profile has the id `{family}`")),
                Some(base) if base.family.as_ref().is_none_or(|(name, _)| name != family) => {
                    return fail(format!(
                        "profile `{family}` does not declare `family: {family}`"
                    ));
                }
                Some(base) => Some(*base),
            }
        }
        _ => None,
    };
    let inherited = |own: &Option<Vec<Regex>>, theirs: fn(&RawApp) -> &Option<Vec<Regex>>| {
        own.clone()
            .or_else(|| base.and_then(|base| theirs(base).clone()))
            .unwrap_or_default()
    };
    let category = app
        .category
        .clone()
        .or_else(|| base.and_then(|base| base.category.clone()))
        .ok_or_else(|| {
            error(
                &app.path,
                app.id_line,
                "category",
                "required field is missing",
            )
        })?;
    let strip = inherited(&app.strip, |base| &base.strip);
    let patterns = inherited(&app.patterns, |base| &base.patterns);
    // An error is reported where the template is written: in the base's file
    // when the member inherits it, with the member's id so that the cause (the
    // member's own patterns) can be found.
    let inherited_entity = if app.entity.is_none() {
        base.and_then(|base| base.entity.as_ref().map(|entity| (base, entity)))
    } else {
        None
    };
    let (entity, file, entity_line, owner) = match (&app.entity, inherited_entity) {
        (Some((entity, line)), _) => (Some(entity.clone()), &app.path, *line, None),
        (None, Some((base, (entity, line)))) => (
            Some(entity.clone()),
            &base.path,
            *line,
            Some(app.id.as_str()),
        ),
        (None, None) => (None, &app.path, app.id_line, None),
    };
    let method = app.method.as_ref().map(|(method, _)| method.clone());
    check_entity(
        entity.as_ref(),
        &patterns,
        method.as_ref().map(Method::field).as_slice(),
        file,
        entity_line,
        owner,
    )?;
    if let Some((method, line)) = &app.method {
        let name = method.field();
        let group = patterns
            .iter()
            .any(|pattern| pattern.capture_names().flatten().any(|group| group == name));
        if group {
            return Err(error(
                &app.path,
                *line,
                "method.field",
                format!("`{name}` is also a group of a pattern"),
            ));
        }
    }
    if method.is_none()
        && let Some(example) = app.examples.iter().find(|e| e.method_value.is_some())
    {
        return Err(error(
            &app.path,
            example.line,
            "examples.method_value",
            "the profile names no `method`",
        ));
    }
    Ok(AppProfile {
        path: app.path.clone(),
        id: app.id.clone(),
        family: app.family.as_ref().map(|(name, _)| name.clone()),
        bundle_ids: app.bundle_ids.iter().map(|(id, _)| id.clone()).collect(),
        app_names: app.app_names.iter().map(|(name, _)| name.clone()).collect(),
        category,
        strip,
        patterns,
        entity,
        method,
        examples: app.examples.clone(),
    })
}

/// A host name exactly as a parsed address spells it.
pub(crate) fn is_canonical_host(host: &str) -> bool {
    parse_web_url(&format!("https://{host}/"))
        // No empty label: `a..b`, `.a` and the trailing dot of `a.` are
        // valid URL hosts, but never the name of a site.
        .is_some_and(|url| url.host_str() == Some(host) && !host.split('.').any(str::is_empty))
}

/// The grammar of an entity key source ([ADR-0022](../../../docs/adr/0022-entity-key.md)):
/// `[a-z0-9][a-z0-9._-]*`, at most 253 bytes. The first host of a site profile
/// (or the suffix of a wildcard) is the source of its keys, so every host must
/// fit: a bracketed literal or other punctuation would give no key. Only the
/// first character of the whole host is restricted, not each label. Keep in
/// sync with `hosts.items.pattern` in `catalog/schema.json`.
fn is_key_source(host: &str) -> bool {
    host.len() <= 253
        && host.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && host
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

/// What follows `*.` in a wildcard host: a domain of at least two labels, so
/// `*.com` cannot claim a whole top-level domain. Its last label is not all
/// digits: a URL parser reads such a host as an IPv4 address.
fn check_wildcard_suffix(field: &Field<'_>, suffix: &str) -> Result<(), LoadError> {
    let last = suffix.rsplit('.').next().unwrap_or(suffix);
    let numeric = !last.is_empty() && last.chars().all(|c| c.is_ascii_digit());
    if suffix.contains('*')
        || !is_canonical_host(suffix)
        || !is_key_source(suffix)
        || !suffix.contains('.')
        || numeric
    {
        return Err(field.error(
            "a wildcard host is `*.` followed by a lowercase domain of at least two labels, \
             such as `*.example.com`",
        ));
    }
    Ok(())
}

/// Returns the profile and the line of each host.
fn read_site(source: &Source<'_>) -> Result<(SiteProfile, Vec<usize>), LoadError> {
    let root = read_root(source)?;
    let root = Field {
        file: source.path,
        path: String::new(),
        node: &root,
    };
    let map = root.map(&["hosts", "category", "url", "entity", "examples"])?;
    let examples = read_examples(&map.require("examples")?, "url", &["url", "expect"])?;
    let mut hosts: Vec<String> = Vec::new();
    let mut lines = Vec::new();
    for item in map.require("hosts")?.non_empty_list()? {
        let host = item.string()?;
        if let Some(suffix) = host.strip_prefix("*.") {
            check_wildcard_suffix(&item, suffix)?;
        } else if host.contains('*') || !is_canonical_host(host) || !is_key_source(host) {
            return Err(item.error(
                "expected a lowercase host name such as `example.com` (letters, digits, `.`, `_` \
                 and `-`, the host not starting with `-` or `_`), or `*.example.com`",
            ));
        }
        if hosts.iter().any(|known| known == host) {
            return Err(item.error("listed twice"));
        }
        if hosts.iter().any(|known| overlap(known, host)) {
            return Err(item.error("overlaps another host of this profile"));
        }
        hosts.push(host.to_owned());
        lines.push(item.node.line);
    }
    let category = map.require("category")?.name()?;
    let wildcard = hosts.iter().any(|host| host.starts_with("*."));
    let (mut patterns, mut keep_query) = (Vec::new(), Vec::new());
    if let Some(url) = map.get("url") {
        let url = url.map(&["patterns", "keep_query"])?;
        if let Some(field) = url.get("patterns") {
            patterns = field.patterns()?;
            if wildcard {
                for (item, pattern) in field.list()?.iter().zip(&patterns) {
                    if pattern
                        .capture_names()
                        .flatten()
                        .any(|name| name == SUBDOMAIN)
                    {
                        return Err(item.error(format!(
                            "`{SUBDOMAIN}` is set by the wildcard host; use another group name"
                        )));
                    }
                }
            }
        }
        if let Some(field) = url.get("keep_query") {
            for item in field.short_list()? {
                let name = item.string()?;
                // Names are compared with the encoded address, so only
                // characters that appear there as written are accepted.
                let literal = |c: char| c.is_ascii_alphanumeric() || "-._~[]%".contains(c);
                if name.is_empty() || !name.chars().all(literal) {
                    return Err(
                        item.error("expected a query parameter name as it appears in the address")
                    );
                }
                if keep_query.iter().any(|known| known == name) {
                    return Err(item.error("listed twice"));
                }
                keep_query.push(name.to_owned());
            }
        }
    }
    let provided: &[&str] = if wildcard { &[SUBDOMAIN] } else { &[] };
    let entity = match map.get("entity") {
        Some(field) => {
            let (entity, line) = read_entity(&field)?;
            check_entity(Some(&entity), &patterns, provided, source.path, line, None)?;
            Some(entity)
        }
        None => None,
    };
    let site = SiteProfile {
        path: source.path.to_owned(),
        hosts,
        category,
        patterns,
        keep_query,
        entity,
        examples,
    };
    Ok((site, lines))
}
