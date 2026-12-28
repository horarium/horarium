use std::fmt;

use horarium_activities::Activity;
use horarium_catalog::{MAX_INPUT_BYTES, MAX_PATTERN_BYTES};
use horarium_model::{EntityKey, EntityKeyError};
use regex::{Regex, RegexBuilder};

/// The deepest nesting of `all`, `any` and `not` a condition may have. A leaf
/// has depth 0, and every combinator around it adds 1.
pub const MAX_DEPTH: usize = 16;

/// The most leaves one condition may have.
pub const MAX_LEAVES: usize = 64;

/// Why a condition could not be built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConditionError {
    /// The pattern does not compile, or compiles to more than the size limit.
    InvalidPattern(String),
    /// The text is not an entity key (ADR-0022), for the given reason.
    InvalidEntityKey(EntityKeyError),
    /// `all` or `any` without a member.
    EmptyCombinator,
    /// A host suffix without a label or with an empty one, such as `""`,
    /// `"."`, `"..example.com"` or `"example..com"`.
    EmptyHostSuffix,
    /// More than [`MAX_DEPTH`] levels of `all`, `any` and `not`.
    TooDeep,
    /// More than [`MAX_LEAVES`] leaves.
    TooManyLeaves,
}

impl fmt::Display for ConditionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPattern(message) => write!(f, "invalid pattern: {message}"),
            Self::InvalidEntityKey(reason) => write!(f, "not an entity key: {reason}"),
            Self::EmptyCombinator => f.write_str("`all` and `any` need at least one member"),
            Self::EmptyHostSuffix => f.write_str("a host suffix needs at least one label"),
            Self::TooDeep => write!(f, "conditions nest at most {MAX_DEPTH} levels deep"),
            Self::TooManyLeaves => write!(f, "a condition has at most {MAX_LEAVES} leaves"),
        }
    }
}

impl std::error::Error for ConditionError {}

/// How a leaf compares a text.
#[derive(Clone, Debug)]
enum Test {
    Equals(String),
    EqualsIgnoreCase(String),
    Contains(String),
    StartsWith(String),
    /// A host suffix with its leading dot, compared ASCII case-insensitively.
    HostSuffix(String),
    Pattern(Regex),
}

impl Test {
    fn holds(&self, text: &str) -> bool {
        match self {
            Self::Equals(expected) => text == expected,
            Self::EqualsIgnoreCase(expected) => text.eq_ignore_ascii_case(expected),
            Self::Contains(needle) => text.contains(needle.as_str()),
            Self::StartsWith(prefix) => text.starts_with(prefix.as_str()),
            Self::HostSuffix(suffix) => {
                // `get` returns `None` when the cut is inside a character, and
                // then the tail cannot equal an ASCII suffix.
                text.len()
                    .checked_sub(suffix.len())
                    .and_then(|from| text.get(from..))
                    .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
            }
            Self::Pattern(pattern) => text.len() <= MAX_INPUT_BYTES && pattern.is_match(text),
        }
    }
}

/// The activity field a leaf reads.
#[derive(Clone, Debug)]
enum Field {
    BundleId,
    AppName,
    Title,
    UrlHost,
    UrlPath,
    Document,
    AppProfile,
    AppFamily,
    SiteHost,
    EntityKey,
    EntityKind,
    Catalog(String),
}

/// The count of leaves a condition needs, by class, as the ranking of
/// [ADR-0023](../../../docs/adr/0023-rule-specificity.md) reads it.
///
/// The five counters are compared left to right: entity, location, title,
/// application, negation. A rule with more of an earlier counter wins whatever
/// the later counters say. The rank is read from the written condition alone,
/// never from the activity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Specificity([u8; 5]);

impl Specificity {
    const ZERO: Self = Self([0; 5]);
    const NEGATION: Self = Self([0, 0, 0, 0, 1]);

    /// The five counters: entity, location, title, application, negation.
    #[must_use]
    pub const fn counters(self) -> [u8; 5] {
        self.0
    }

    fn of_leaf(field: &Field) -> Self {
        // No wildcard arm: a new field does not compile until it has a class.
        let mut counters = [0; 5];
        let index = match field {
            Field::EntityKey => 0,
            Field::UrlHost | Field::SiteHost | Field::UrlPath | Field::Document => 1,
            // A catalog field may be cut out of the title, so it ranks as one.
            Field::Title | Field::Catalog(_) => 2,
            Field::BundleId
            | Field::AppName
            | Field::AppProfile
            | Field::AppFamily
            | Field::EntityKind => 3,
        };
        counters[index] = 1;
        Self(counters)
    }

    // The sum cannot overflow: a condition has at most `MAX_LEAVES` leaves.
    fn plus(self, other: Self) -> Self {
        let mut counters = self.0;
        for (sum, add) in counters.iter_mut().zip(other.0) {
            *sum += add;
        }
        Self(counters)
    }
}

#[derive(Clone, Debug)]
enum Node {
    Leaf(Field, Test),
    All(Vec<Condition>),
    Any(Vec<Condition>),
    Not(Box<Condition>),
}

/// A test on one activity, built from leaves and `all`, `any` and `not`.
///
/// A condition is valid by construction: every pattern compiled, no `all` or
/// `any` is empty, nesting is at most [`MAX_DEPTH`] and there are at most
/// [`MAX_LEAVES`] leaves. So [`matches`](Self::matches) cannot fail and its
/// recursion is bounded.
///
/// Text comparisons are case-sensitive, except the bundle identifier, the URL
/// host, the site host and the entity kind, which compare ASCII
/// case-insensitively. A pattern may start with
/// `(?i)`. A leaf on a value the activity does not have (no title, no URL, no
/// document, no profile, no site, no entity, a missing catalog field) is
/// false, so `not` of it is true. A pattern never matches a value longer than
/// [`MAX_INPUT_BYTES`]. An [`entity_key`](Self::entity_key) leaf compares the
/// stored form of the key after the same normalization as [`EntityKey`].
#[derive(Clone, Debug)]
pub struct Condition {
    node: Node,
    depth: usize,
    leaves: usize,
}

impl Condition {
    fn leaf(field: Field, test: Test) -> Self {
        Self {
            node: Node::Leaf(field, test),
            depth: 0,
            leaves: 1,
        }
    }

    fn pattern(field: Field, pattern: &str) -> Result<Self, ConditionError> {
        let regex = RegexBuilder::new(pattern)
            .size_limit(MAX_PATTERN_BYTES)
            .build()
            .map_err(|error| ConditionError::InvalidPattern(error.to_string()))?;
        Ok(Self::leaf(field, Test::Pattern(regex)))
    }

    /// The application bundle identifier equals `id`, ASCII case-insensitively.
    #[must_use]
    pub fn bundle_id(id: &str) -> Self {
        Self::leaf(Field::BundleId, Test::EqualsIgnoreCase(id.to_owned()))
    }

    /// The application name equals `name`.
    #[must_use]
    pub fn app_name(name: &str) -> Self {
        Self::leaf(Field::AppName, Test::Equals(name.to_owned()))
    }

    /// The activity's cleaned title equals `title`.
    #[must_use]
    pub fn title_equals(title: &str) -> Self {
        Self::leaf(Field::Title, Test::Equals(title.to_owned()))
    }

    /// The activity's cleaned title contains `text`.
    #[must_use]
    pub fn title_contains(text: &str) -> Self {
        Self::leaf(Field::Title, Test::Contains(text.to_owned()))
    }

    /// The activity's cleaned title starts with `prefix`.
    #[must_use]
    pub fn title_starts_with(prefix: &str) -> Self {
        Self::leaf(Field::Title, Test::StartsWith(prefix.to_owned()))
    }

    /// The activity's cleaned title matches `pattern` anywhere.
    ///
    /// # Errors
    ///
    /// [`ConditionError::InvalidPattern`] when the pattern does not compile
    /// within the size limit.
    pub fn title_pattern(pattern: &str) -> Result<Self, ConditionError> {
        Self::pattern(Field::Title, pattern)
    }

    /// The URL host equals `host`, ASCII case-insensitively. A trailing dot
    /// is ignored on both sides, as in the catalog.
    ///
    /// `host` is compared with the host as the URL stores it: an
    /// internationalised name in its `xn--` form, an IPv6 address in brackets.
    #[must_use]
    pub fn url_host(host: &str) -> Self {
        let host = host.trim_end_matches('.');
        Self::leaf(Field::UrlHost, Test::EqualsIgnoreCase(host.to_owned()))
    }

    /// The URL host ends with `.suffix`, ASCII case-insensitively: a
    /// subdomain of `suffix`, but not `suffix` itself. A leading dot in
    /// `suffix` is optional, and a trailing dot is ignored on both sides.
    /// `suffix` is spelled as for [`url_host`](Self::url_host).
    ///
    /// # Errors
    ///
    /// [`ConditionError::EmptyHostSuffix`] when `suffix` has no label or an
    /// empty one, which no host can end with.
    pub fn url_host_suffix(suffix: &str) -> Result<Self, ConditionError> {
        let label = suffix.strip_prefix('.').unwrap_or(suffix);
        let label = label.trim_end_matches('.');
        if label.split('.').any(str::is_empty) {
            return Err(ConditionError::EmptyHostSuffix);
        }
        Ok(Self::leaf(
            Field::UrlHost,
            Test::HostSuffix(format!(".{label}")),
        ))
    }

    /// The URL path starts with `prefix`. The path is percent-encoded, as the
    /// URL stores it: a space is `%20`.
    ///
    /// The prefix is a text prefix, not a run of path segments: `/issues`
    /// also matches `/issues-archive`. End it with `/` to match only below a
    /// segment.
    #[must_use]
    pub fn url_path_starts_with(prefix: &str) -> Self {
        Self::leaf(Field::UrlPath, Test::StartsWith(prefix.to_owned()))
    }

    /// The URL path matches `pattern` anywhere. The path is percent-encoded, as
    /// for [`url_path_starts_with`](Self::url_path_starts_with).
    ///
    /// # Errors
    ///
    /// [`ConditionError::InvalidPattern`] when the pattern does not compile
    /// within the size limit.
    pub fn url_path_pattern(pattern: &str) -> Result<Self, ConditionError> {
        Self::pattern(Field::UrlPath, pattern)
    }

    /// The document path starts with `prefix`.
    ///
    /// The prefix is a text prefix, not a run of path components: `/work`
    /// also matches `/workshop/plan.md`. End it with `/` to match only inside
    /// a directory.
    ///
    /// The path is compared as UTF-8 text: a byte that is not valid UTF-8
    /// reads as U+FFFD, the replacement character.
    #[must_use]
    pub fn document_starts_with(prefix: &str) -> Self {
        Self::leaf(Field::Document, Test::StartsWith(prefix.to_owned()))
    }

    /// The document path matches `pattern` anywhere. The path is read as for
    /// [`document_starts_with`](Self::document_starts_with).
    ///
    /// # Errors
    ///
    /// [`ConditionError::InvalidPattern`] when the pattern does not compile
    /// within the size limit.
    pub fn document_pattern(pattern: &str) -> Result<Self, ConditionError> {
        Self::pattern(Field::Document, pattern)
    }

    /// The `id` of the matched application profile equals `id`.
    #[must_use]
    pub fn app_profile(id: &str) -> Self {
        Self::leaf(Field::AppProfile, Test::Equals(id.to_owned()))
    }

    /// The `family` of the matched application profile equals `family`.
    #[must_use]
    pub fn app_family(family: &str) -> Self {
        Self::leaf(Field::AppFamily, Test::Equals(family.to_owned()))
    }

    /// The host of the matched site profile equals `host`: the first `hosts`
    /// entry, or the suffix of a wildcard entry. Never the host of the
    /// address itself. Compared ASCII case-insensitively, as
    /// [`url_host`](Self::url_host).
    #[must_use]
    pub fn site_host(host: &str) -> Self {
        Self::leaf(Field::SiteHost, Test::EqualsIgnoreCase(host.to_owned()))
    }

    /// The activity's entity key equals `key` after the same normalization as
    /// [`EntityKey`] (ADR-0022): source and kind ASCII-lowercased, id trimmed.
    /// This is the leaf a pinned "entity → project" decision uses.
    ///
    /// # Errors
    ///
    /// [`ConditionError::InvalidEntityKey`] when `key` is not a valid key.
    pub fn entity_key(key: &str) -> Result<Self, ConditionError> {
        let parsed: EntityKey = key.parse().map_err(ConditionError::InvalidEntityKey)?;
        Ok(Self::leaf(
            Field::EntityKey,
            Test::Equals(parsed.to_string()),
        ))
    }

    /// The kind of the activity's entity equals `kind`, ASCII
    /// case-insensitively, as [`EntityKey`] lowercases the kind.
    #[must_use]
    pub fn entity_kind(kind: &str) -> Self {
        Self::leaf(Field::EntityKind, Test::EqualsIgnoreCase(kind.to_owned()))
    }

    /// The catalog field `name` equals `value`.
    #[must_use]
    pub fn field_equals(name: &str, value: &str) -> Self {
        Self::leaf(
            Field::Catalog(name.to_owned()),
            Test::Equals(value.to_owned()),
        )
    }

    /// The catalog field `name` contains `text`.
    #[must_use]
    pub fn field_contains(name: &str, text: &str) -> Self {
        Self::leaf(
            Field::Catalog(name.to_owned()),
            Test::Contains(text.to_owned()),
        )
    }

    /// The catalog field `name` starts with `prefix`.
    #[must_use]
    pub fn field_starts_with(name: &str, prefix: &str) -> Self {
        Self::leaf(
            Field::Catalog(name.to_owned()),
            Test::StartsWith(prefix.to_owned()),
        )
    }

    /// The catalog field `name` matches `pattern` anywhere.
    ///
    /// # Errors
    ///
    /// [`ConditionError::InvalidPattern`] when the pattern does not compile
    /// within the size limit.
    pub fn field_pattern(name: &str, pattern: &str) -> Result<Self, ConditionError> {
        Self::pattern(Field::Catalog(name.to_owned()), pattern)
    }

    /// Holds when every member holds.
    ///
    /// # Errors
    ///
    /// [`ConditionError::EmptyCombinator`] without members,
    /// [`ConditionError::TooDeep`] or [`ConditionError::TooManyLeaves`] over
    /// the limits.
    pub fn all(members: Vec<Self>) -> Result<Self, ConditionError> {
        Self::combine(members, Node::All)
    }

    /// Holds when at least one member holds.
    ///
    /// # Errors
    ///
    /// As [`all`](Self::all).
    pub fn any(members: Vec<Self>) -> Result<Self, ConditionError> {
        Self::combine(members, Node::Any)
    }

    /// Holds when `inner` does not.
    ///
    /// # Errors
    ///
    /// [`ConditionError::TooDeep`] when `inner` is already [`MAX_DEPTH`] deep.
    // Named after the combinator; it takes a condition and can fail, so it is
    // not `std::ops::Not`.
    #[allow(clippy::should_implement_trait)]
    pub fn not(inner: Self) -> Result<Self, ConditionError> {
        let depth = inner.depth + 1;
        if depth > MAX_DEPTH {
            return Err(ConditionError::TooDeep);
        }
        Ok(Self {
            leaves: inner.leaves,
            node: Node::Not(Box::new(inner)),
            depth,
        })
    }

    fn combine(members: Vec<Self>, node: fn(Vec<Self>) -> Node) -> Result<Self, ConditionError> {
        if members.is_empty() {
            return Err(ConditionError::EmptyCombinator);
        }
        let depth = members.iter().map(|member| member.depth).max().unwrap_or(0) + 1;
        if depth > MAX_DEPTH {
            return Err(ConditionError::TooDeep);
        }
        let leaves = members.iter().map(|member| member.leaves).sum::<usize>();
        if leaves > MAX_LEAVES {
            return Err(ConditionError::TooManyLeaves);
        }
        Ok(Self {
            node: node(members),
            depth,
            leaves,
        })
    }

    /// How specific the condition is, read from its written form.
    ///
    /// A leaf counts 1 in the counter of its class. `all` adds its members,
    /// `any` takes its lowest member (it is only as specific as its weakest
    /// branch, so the activity cannot change the rank), and `not` counts 1 as
    /// a negation whatever it holds. See ADR-0023.
    #[must_use]
    pub fn specificity(&self) -> Specificity {
        match &self.node {
            Node::Leaf(field, _) => Specificity::of_leaf(field),
            Node::All(members) => members.iter().fold(Specificity::ZERO, |sum, member| {
                sum.plus(member.specificity())
            }),
            Node::Any(members) => members
                .iter()
                .map(Self::specificity)
                .min()
                .unwrap_or(Specificity::ZERO),
            Node::Not(_) => Specificity::NEGATION,
        }
    }

    /// Whether the activity satisfies the condition.
    #[must_use]
    pub fn matches(&self, activity: &Activity) -> bool {
        match &self.node {
            Node::Leaf(field, test) => match field {
                Field::BundleId => test.holds(&activity.app.bundle_id),
                Field::AppName => test.holds(&activity.app.name),
                Field::Title => activity
                    .title
                    .as_deref()
                    .is_some_and(|title| test.holds(title)),
                Field::UrlHost => activity
                    .url
                    .as_ref()
                    .and_then(|url| url.host_str())
                    .is_some_and(|host| test.holds(host.trim_end_matches('.'))),
                Field::UrlPath => activity
                    .url
                    .as_ref()
                    .is_some_and(|url| test.holds(url.path())),
                Field::Document => activity
                    .document
                    .as_deref()
                    .is_some_and(|path| test.holds(&path.to_string_lossy())),
                Field::AppProfile => activity
                    .app_profile
                    .as_deref()
                    .is_some_and(|id| test.holds(id)),
                Field::AppFamily => activity
                    .app_family
                    .as_deref()
                    .is_some_and(|family| test.holds(family)),
                Field::SiteHost => activity
                    .site_host
                    .as_deref()
                    .is_some_and(|host| test.holds(host)),
                Field::EntityKey => activity
                    .entity
                    .as_ref()
                    .is_some_and(|key| test.holds(&key.to_string())),
                Field::EntityKind => activity
                    .entity
                    .as_ref()
                    .is_some_and(|key| test.holds(key.kind())),
                Field::Catalog(name) => activity
                    .fields
                    .get(name)
                    .is_some_and(|value| test.holds(value)),
            },
            Node::All(members) => members.iter().all(|member| member.matches(activity)),
            Node::Any(members) => members.iter().any(|member| member.matches(activity)),
            Node::Not(inner) => !inner.matches(activity),
        }
    }
}
