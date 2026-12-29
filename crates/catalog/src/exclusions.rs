//! What is never recorded: applications and sites, listed as data
//! (`catalog/exclusions.yaml`, ADR-0012).

use std::collections::BTreeSet;

use crate::Kind;
use crate::error::LoadError;
use crate::load::{Field, Source, is_canonical_host, read_root};

const BUILT_IN: &str = include_str!("../../../catalog/exclusions.yaml");

/// A list of excluded applications and sites.
///
/// There is no `Default`: the only constructors are [`Exclusions::built_in`]
/// and [`Exclusions::parse`]. `parse` reads a user's list, which may be empty
/// and only adds to the built-in one through [`Exclusions::extend`]; the list
/// given to `PrivacyFilter` starts from `built_in` (ADR-0012).
///
/// ```compile_fail,E0599
/// let _ = horarium_catalog::Exclusions::default();
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exclusions {
    /// In ASCII lowercase: macOS compares bundle identifiers without case.
    bundle_ids: BTreeSet<String>,
    hosts: BTreeSet<String>,
}

impl Exclusions {
    /// Accumulator for `parse`. Not public, so an empty list never stands in
    /// for one that could not be read (ADR-0012).
    fn empty() -> Self {
        Self {
            bundle_ids: BTreeSet::new(),
            hosts: BTreeSet::new(),
        }
    }

    /// The list shipped with Horarium: password managers.
    ///
    /// # Panics
    ///
    /// If `catalog/exclusions.yaml` was invalid at build time, which the tests
    /// rule out. Recording without the list is never the fallback.
    #[must_use]
    pub fn built_in() -> Self {
        Self::parse("catalog/exclusions.yaml", BUILT_IN).expect("the built-in list is valid")
    }

    /// Reads a list. `path` is used in error messages only.
    ///
    /// # Errors
    ///
    /// The first problem found. A caller must not start collecting with a list
    /// it could not read.
    pub fn parse(path: &str, text: &str) -> Result<Self, LoadError> {
        let node = read_root(&Source {
            // The kind plays no part in reading the YAML.
            kind: Kind::App,
            path,
            text,
        })?;
        let root = Field {
            file: path,
            path: String::new(),
            node: &node,
        };
        let map = root.map(&["bundle_ids", "hosts"])?;
        let mut exclusions = Self::empty();
        if let Some(field) = map.get("bundle_ids") {
            for item in field.list()? {
                let id = item.string()?;
                if id.is_empty() {
                    return Err(item.error("must not be empty"));
                }
                if id.contains('*') {
                    return Err(item.error(
                        "a bundle identifier is written in full, such as \
                         `com.example.app`; `*` is not a wildcard here and \
                         would exclude no application",
                    ));
                }
                exclusions.bundle_ids.insert(id.to_ascii_lowercase());
            }
        }
        if let Some(field) = map.get("hosts") {
            for item in field.list()? {
                let host = item.string()?;
                if !is_canonical_host(host) {
                    return Err(item.error(
                        "expected a lowercase host name such as `example.com` \
                         (punycode for other scripts), without scheme, port or `*`",
                    ));
                }
                exclusions.hosts.insert(host.to_owned());
            }
        }
        Ok(exclusions)
    }

    /// Adds everything `other` excludes. A list can only add to another.
    pub fn extend(&mut self, other: Self) {
        self.bundle_ids.extend(other.bundle_ids);
        self.hosts.extend(other.hosts);
    }

    #[must_use]
    pub fn excludes_app(&self, bundle_id: &str) -> bool {
        self.bundle_ids.contains(&bundle_id.to_ascii_lowercase())
    }

    /// Whether the host or a domain above it is listed. `host` is spelled as a
    /// parsed address spells it; a trailing dot makes no difference.
    #[must_use]
    pub fn excludes_host(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        self.hosts.iter().any(|listed| {
            host.strip_suffix(listed.as_str())
                .is_some_and(|below| below.is_empty() || below.ends_with('.'))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bundle_identifier_with_a_wildcard_is_rejected_with_its_line_and_field() {
        let error = Exclusions::parse("user.yaml", "bundle_ids:\n  - \"com.example.*\"\n")
            .expect_err("a wildcard is not a bundle identifier");
        assert_eq!(error.file, "user.yaml");
        assert_eq!(error.line, 2);
        assert_eq!(error.field, "bundle_ids[0]");
        assert!(error.message.contains("written in full"), "{error}");
    }

    #[test]
    fn a_wildcard_anywhere_in_a_bundle_identifier_is_rejected() {
        for id in ["*", "*.example.app", "com.*.app", "com.example.a*"] {
            let text = format!("bundle_ids: [\"{id}\"]\n");
            assert!(Exclusions::parse("user.yaml", &text).is_err(), "{id}");
        }
    }

    #[test]
    fn a_full_bundle_identifier_still_loads() {
        let list =
            Exclusions::parse("user.yaml", "bundle_ids: [com.example.App]\n").expect("valid list");
        assert!(list.excludes_app("com.example.app"));
    }
}
