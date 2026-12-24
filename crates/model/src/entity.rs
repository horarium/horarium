//! The entity key: the unit of project assignment and of a model decision
//! (`docs/architecture.md` §6). Its string form is a stored format, fixed by
//! ADR-0022.

use std::error::Error;
use std::fmt;
use std::str::FromStr;

/// Longest source, in bytes: the longest host name.
pub const MAX_SOURCE_BYTES: usize = 253;
/// Longest kind, in bytes.
pub const MAX_KIND_BYTES: usize = 32;
/// Longest id, in bytes.
pub const MAX_ID_BYTES: usize = 1024;

/// A normalized triple of source, kind and id, written `source:kind:id`, for
/// example `github.com:repo:acme/shop`.
///
/// Source and kind are lowercase ASCII tokens. The id is trimmed of
/// surrounding whitespace and otherwise kept as given, case and Unicode form
/// included (ADR-0022).
// No `Ord`: the derived order (source, kind, id) differs from the order of the
// stored text, because `:` sorts after `.` and `-`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EntityKey {
    source: String,
    kind: String,
    id: String,
}

impl EntityKey {
    /// Normalizes and validates the three parts.
    ///
    /// # Errors
    ///
    /// [`EntityKeyError`] if a part is empty, too long, or has a character
    /// its grammar does not allow. The parts are checked in the order source,
    /// kind, id, and each part for emptiness, then length, then grammar; the
    /// first failed check names the error.
    pub fn new(source: &str, kind: &str, id: &str) -> Result<Self, EntityKeyError> {
        // Lengths are checked before lowercasing, so an over-long input is
        // rejected without being copied.
        if source.is_empty() {
            return Err(EntityKeyError::EmptySource);
        }
        if source.len() > MAX_SOURCE_BYTES {
            return Err(EntityKeyError::SourceTooLong);
        }
        let source = source.to_ascii_lowercase();
        if !is_token(&source, true) {
            return Err(EntityKeyError::InvalidSource);
        }
        if kind.is_empty() {
            return Err(EntityKeyError::EmptyKind);
        }
        if kind.len() > MAX_KIND_BYTES {
            return Err(EntityKeyError::KindTooLong);
        }
        let kind = kind.to_ascii_lowercase();
        if !is_token(&kind, false) {
            return Err(EntityKeyError::InvalidKind);
        }
        let id = id.trim();
        if id.is_empty() {
            return Err(EntityKeyError::EmptyId);
        }
        if id.len() > MAX_ID_BYTES {
            return Err(EntityKeyError::IdTooLong);
        }
        if id.chars().any(char::is_control) {
            return Err(EntityKeyError::ControlInId);
        }
        Ok(Self {
            source,
            kind,
            id: id.to_owned(),
        })
    }

    /// The source: a host, or the family or id of an app profile.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The kind, for example `repo`.
    #[must_use]
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// The identifier within the source and kind; it may contain `:`.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }
}

/// `[a-z0-9][a-z0-9_-]*`, and also `.` when `dots` is set (a source).
fn is_token(text: &str, dots: bool) -> bool {
    let mut bytes = text.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && bytes.all(|b| {
            b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || b == b'_'
                || b == b'-'
                || (dots && b == b'.')
        })
}

impl fmt::Display for EntityKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.source, self.kind, self.id)
    }
}

impl FromStr for EntityKey {
    type Err = EntityKeyError;

    /// Splits at the first two colons; the rest, colons included, is the id.
    /// The parts then go through [`EntityKey::new`], which trims and checks
    /// them.
    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let mut parts = input.splitn(3, ':');
        match (parts.next(), parts.next(), parts.next()) {
            (Some(source), Some(kind), Some(id)) => Self::new(source, kind, id),
            _ => Err(EntityKeyError::MissingPart),
        }
    }
}

/// Why an [`EntityKey`] could not be built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EntityKeyError {
    /// The text has fewer than three colon-separated parts.
    MissingPart,
    /// The source is empty.
    EmptySource,
    /// The source is longer than [`MAX_SOURCE_BYTES`].
    SourceTooLong,
    /// The source is not `[a-z0-9][a-z0-9._-]*`.
    InvalidSource,
    /// The kind is empty.
    EmptyKind,
    /// The kind is longer than [`MAX_KIND_BYTES`].
    KindTooLong,
    /// The kind is not `[a-z0-9][a-z0-9_-]*`.
    InvalidKind,
    /// The id is empty after trimming.
    EmptyId,
    /// The id is longer than [`MAX_ID_BYTES`].
    IdTooLong,
    /// The id contains a control character.
    ControlInId,
}

impl fmt::Display for EntityKeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MissingPart => "an entity key is source:kind:id",
            Self::EmptySource => "the source is empty",
            Self::SourceTooLong => "the source is too long",
            Self::InvalidSource => "the source is not a lowercase host-like token",
            Self::EmptyKind => "the kind is empty",
            Self::KindTooLong => "the kind is too long",
            Self::InvalidKind => "the kind is not a lowercase token",
            Self::EmptyId => "the id is empty",
            Self::IdTooLong => "the id is too long",
            Self::ControlInId => "the id contains a control character",
        })
    }
}

impl Error for EntityKeyError {}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn parses_the_documented_example() {
        let key: EntityKey = "github.com:repo:acme/shop".parse().unwrap();
        assert_eq!(key.source(), "github.com");
        assert_eq!(key.kind(), "repo");
        assert_eq!(key.id(), "acme/shop");
        assert_eq!(key.to_string(), "github.com:repo:acme/shop");
    }

    #[test]
    fn an_id_with_colons_round_trips() {
        let key: EntityKey = "excel:document:a:b::c".parse().unwrap();
        assert_eq!(key.id(), "a:b::c");
        assert_eq!(key.to_string().parse::<EntityKey>(), Ok(key));
    }

    #[test]
    fn source_and_kind_are_lowercased_and_the_id_only_trimmed() {
        let key = EntityKey::new("GitHub.COM", "Repo", "  Acme/Shop\t").unwrap();
        assert_eq!(key.to_string(), "github.com:repo:Acme/Shop");
        let nfd = "e\u{301}";
        assert_eq!(EntityKey::new("a", "b", nfd).unwrap().id(), nfd);
        assert_eq!(EntityKey::new("a", "b", "x  y").unwrap().id(), "x  y");
    }

    #[test]
    fn rejects_what_the_adr_names() {
        let long = |n| "a".repeat(n);
        assert_eq!("a:b".parse::<EntityKey>(), Err(EntityKeyError::MissingPart));
        assert_eq!("".parse::<EntityKey>(), Err(EntityKeyError::MissingPart));
        assert_eq!(
            EntityKey::new("", "k", "i"),
            Err(EntityKeyError::EmptySource)
        );
        assert_eq!(
            EntityKey::new(&long(254), "k", "i"),
            Err(EntityKeyError::SourceTooLong)
        );
        assert_eq!(EntityKey::new(&long(253), "k", "i").map(|_| ()), Ok(()));
        for source in [
            ".a", "-a", "_a", "a b", "a:b", "[::1]", "é", "a/b", "a+b", "a~b", "a!b", "*.a",
        ] {
            assert_eq!(
                EntityKey::new(source, "k", "i"),
                Err(EntityKeyError::InvalidSource),
                "{source}"
            );
        }
        assert_eq!(EntityKey::new("s", "", "i"), Err(EntityKeyError::EmptyKind));
        assert_eq!(
            EntityKey::new("s", &long(33), "i"),
            Err(EntityKeyError::KindTooLong)
        );
        assert_eq!(EntityKey::new("s", &long(32), "i").map(|_| ()), Ok(()));
        for kind in ["_a", "a.b", "a b", "a:b"] {
            assert_eq!(
                EntityKey::new("s", kind, "i"),
                Err(EntityKeyError::InvalidKind),
                "{kind}"
            );
        }
        assert_eq!(
            EntityKey::new("s", "k", " \t "),
            Err(EntityKeyError::EmptyId)
        );
        assert_eq!(
            EntityKey::new("s", "k", &long(1025)),
            Err(EntityKeyError::IdTooLong)
        );
        assert_eq!(EntityKey::new("s", "k", &long(1024)).map(|_| ()), Ok(()));
        // Limits count bytes, not characters.
        assert_eq!(
            EntityKey::new("s", "k", &"é".repeat(512)).map(|_| ()),
            Ok(())
        );
        assert_eq!(
            EntityKey::new("s", "k", &"é".repeat(513)),
            Err(EntityKeyError::IdTooLong)
        );
        for id in ["a\nb", "a\0b", "a\u{7f}b", "a\u{85}b"] {
            assert_eq!(
                EntityKey::new("s", "k", id),
                Err(EntityKeyError::ControlInId),
                "{id:?}"
            );
        }
    }

    #[test]
    fn the_first_failed_check_names_the_error() {
        let long = |c: &str, n| c.repeat(n);
        assert_eq!(
            EntityKey::new(&long("_", 254), "k", "i"),
            Err(EntityKeyError::SourceTooLong)
        );
        assert_eq!(
            EntityKey::new("s", &long("_", 33), "i"),
            Err(EntityKeyError::KindTooLong)
        );
        assert_eq!(
            EntityKey::new("s", "k", &long("\u{1}", 1025)),
            Err(EntityKeyError::IdTooLong)
        );
        assert_eq!(
            EntityKey::new("_", "", ""),
            Err(EntityKeyError::InvalidSource)
        );
        assert_eq!(
            EntityKey::new("s", "_", ""),
            Err(EntityKeyError::InvalidKind)
        );
    }

    proptest! {
        #[test]
        fn display_and_parse_round_trip_and_new_is_idempotent(
            source in "[a-zA-Z0-9][a-zA-Z0-9._-]{0,20}",
            kind in "[a-zA-Z0-9][a-zA-Z0-9_-]{0,20}",
            id in "\\PC{0,40}",
        ) {
            if let Ok(key) = EntityKey::new(&source, &kind, &id) {
                prop_assert_eq!(key.to_string().parse::<EntityKey>(), Ok(key.clone()));
                prop_assert_eq!(
                    EntityKey::new(key.source(), key.kind(), key.id()),
                    Ok(key)
                );
            }
        }

        #[test]
        fn arbitrary_input_never_panics_and_accepted_keys_are_stable(
            text in "\\PC{0,60}",
            source in "[a-zA-Z0-9][a-zA-Z0-9._-]{0,20}",
            kind in "[a-zA-Z0-9][a-zA-Z0-9_-]{0,20}",
            id in "\\PC{0,40}",
        ) {
            // Arbitrary text must not panic; text in the key shape, parsed
            // from its string, must be stable under Display and FromStr.
            let _ = text.parse::<EntityKey>();
            if let Ok(key) = format!("{source}:{kind}:{id}").parse::<EntityKey>() {
                prop_assert_eq!(key.to_string().parse::<EntityKey>(), Ok(key));
            }
        }

        #[test]
        fn accepted_shapes_always_build(
            source in "[a-zA-Z0-9][a-zA-Z0-9._-]{0,20}",
            kind in "[a-zA-Z0-9][a-zA-Z0-9_-]{0,20}",
            id in "[^\\x00-\\x1f\\x7f-\\x9f]{1,40}",
        ) {
            prop_assume!(!id.trim().is_empty());
            let key = EntityKey::new(&source, &kind, &id).unwrap();
            prop_assert_eq!(key.to_string().parse::<EntityKey>(), Ok(key));
        }
    }
}
