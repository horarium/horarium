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
        })
        .map_err(|mut error| {
            // An unquoted `*.example.com` is a YAML alias, so the parser
            // rejects the file before the check of the hosts below.
            let line = text.lines().nth(error.line.saturating_sub(1));
            // The parser says "unknown anchor", the loader "aliases are not
            // allowed". "anchors and tags" is about `&` and `!`, not `*`.
            let alias = ["unknown anchor", "aliases are not allowed"]
                .iter()
                .any(|word| error.message.contains(word));
            if alias && line.is_some_and(|line| line.contains('*')) {
                error.message.push_str(
                    "; an unquoted leading `*` is a YAML alias, and `*` is not a wildcard in \
                     this file: under `hosts` write `example.com`, which already covers its \
                     subdomains, and under `bundle_ids` write the full identifier",
                );
            }
            error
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
                exclusions.bundle_ids.insert(id.to_ascii_lowercase());
            }
        }
        if let Some(field) = map.get("hosts") {
            for item in field.list()? {
                let host = item.string()?;
                if host.contains('*') {
                    return Err(item.error(
                        "a host cannot contain `*`: a listed host already covers its \
                         subdomains, so write `example.com`, not `*.example.com`",
                    ));
                }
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

    fn host_error(host: &str) -> String {
        Exclusions::parse("x.yaml", &format!("hosts:\n  - \"{host}\"\n"))
            .expect_err("a host with `*` is rejected")
            .to_string()
    }

    #[test]
    fn a_host_with_a_wildcard_is_rejected_with_its_place() {
        for host in ["*.example.com", "a*.example.com", "example.*"] {
            let message = host_error(host);
            assert!(message.contains("x.yaml"), "{message}");
            assert!(message.contains("hosts"), "{message}");
            assert!(message.contains("x.yaml:2: hosts[0]:"), "{message}");
            assert!(
                message.contains("already covers its subdomains"),
                "{message}"
            );
        }
    }

    #[test]
    fn an_unquoted_leading_wildcard_gets_the_same_advice() {
        for text in ["hosts:\n  - *.example.com\n", "\nhosts: [*.example.com]\n"] {
            let message = Exclusions::parse("x.yaml", text)
                .expect_err("YAML reads a leading `*` as an alias")
                .to_string();
            assert!(message.starts_with("x.yaml:2: "), "{message}");
            assert!(
                message.contains("already covers its subdomains"),
                "{message}"
            );
        }
    }

    #[test]
    fn another_yaml_error_on_a_line_with_a_star_gets_no_advice() {
        for (text, expected) in [
            ("hosts: []\nhosts: [] # *.example.com\n", "duplicate key"),
            (
                "hosts:\n  - !str \"*.example.com\"\n",
                "anchors and tags are not allowed",
            ),
        ] {
            let message = Exclusions::parse("x.yaml", text)
                .expect_err("invalid")
                .to_string();
            assert!(message.contains(expected), "{message}");
            assert!(!message.contains("wildcard"), "{message}");
        }
    }

    #[test]
    fn a_listed_host_covers_its_subdomains() {
        let list = Exclusions::parse("x.yaml", "hosts: [example.com]\n").expect("list");
        assert!(list.excludes_host("a.example.com"));
    }
}
