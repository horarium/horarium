//! Project tree types: identifiers, colors, and a validated tree.
//!
//! Rules name a project by its path, for example `clients/acme/warehouse`
//! (`docs/architecture.md` §8). Sibling names are unique after
//! [`str::to_lowercase`], so a path identifies at most one project.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt;
use std::str::FromStr;

/// Identifier of a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProjectId(u64);

impl ProjectId {
    /// Wraps a numeric identifier.
    #[must_use]
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    /// The numeric identifier.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for ProjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A project color, stored and displayed as lowercase `#rrggbb`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    r: u8,
    g: u8,
    b: u8,
}

impl Color {
    /// Parses `#rrggbb`. Hex digits may be upper or lower case.
    ///
    /// # Errors
    ///
    /// [`ColorError`] if the string is not exactly `#` followed by six hex
    /// digits.
    pub fn parse(input: &str) -> Result<Self, ColorError> {
        let Some(digits) = input.strip_prefix('#') else {
            return Err(ColorError::MissingHash);
        };
        if digits.chars().count() != 6 {
            return Err(ColorError::WrongLength);
        }
        if !digits.is_ascii() {
            return Err(ColorError::InvalidHexDigit);
        }
        let mut bytes = [0_u8; 3];
        for (i, chunk) in digits.as_bytes().as_chunks::<2>().0.iter().enumerate() {
            bytes[i] = parse_hex_byte(chunk[0], chunk[1])?;
        }
        Ok(Self {
            r: bytes[0],
            g: bytes[1],
            b: bytes[2],
        })
    }
}

impl FromStr for Color {
    type Err = ColorError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

fn parse_hex_byte(hi: u8, lo: u8) -> Result<u8, ColorError> {
    Ok((hex_nibble(hi)? << 4) | hex_nibble(lo)?)
}

fn hex_nibble(byte: u8) -> Result<u8, ColorError> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(ColorError::InvalidHexDigit),
    }
}

/// Why a [`Color`] could not be parsed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorError {
    /// The string does not start with `#`.
    MissingHash,
    /// After `#` there are not exactly six characters.
    WrongLength,
    /// A character after `#` is not an ASCII hex digit.
    InvalidHexDigit,
}

impl fmt::Display for ColorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingHash => f.write_str("color must start with '#'"),
            Self::WrongLength => f.write_str("color must be '#' followed by six hex digits"),
            Self::InvalidHexDigit => {
                f.write_str("color contains a character that is not a hex digit")
            }
        }
    }
}

impl Error for ColorError {}

/// One project in the tree.
///
/// The billable flag is this project's own flag and is not inherited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    /// Identifier, unique in the tree.
    pub id: ProjectId,
    /// Parent project, or `None` for a root.
    pub parent: Option<ProjectId>,
    /// Display name. Must be non-blank, without leading or trailing
    /// whitespace, and must not contain `/`.
    pub name: String,
    /// Display color.
    pub color: Color,
    /// Whether time on this project is billable.
    pub billable: bool,
    /// Whether this project is archived. Descendants count as archived too.
    pub archived: bool,
}

/// A validated project tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectTree {
    projects: HashMap<ProjectId, Project>,
    roots: Vec<ProjectId>,
    children: HashMap<ProjectId, Vec<ProjectId>>,
}

impl ProjectTree {
    /// Builds a tree from `projects`.
    ///
    /// # Errors
    ///
    /// [`TreeError`] if an id is duplicated, a parent is missing, the parent
    /// links form a cycle, a name is invalid, or two siblings share a name
    /// after [`str::to_lowercase`]. When the input has several problems, the
    /// error is the same on every run: ids and names are checked in input
    /// order, the other checks in ascending project id order.
    pub fn new(projects: Vec<Project>) -> Result<Self, TreeError> {
        let mut by_id = HashMap::with_capacity(projects.len());
        for project in projects {
            if by_id.contains_key(&project.id) {
                return Err(TreeError::DuplicateId(project.id));
            }
            validate_name(&project)?;
            by_id.insert(project.id, project);
        }
        let mut ids: Vec<ProjectId> = by_id.keys().copied().collect();
        ids.sort_unstable();

        for project in ids.iter().map(|id| &by_id[id]) {
            if let Some(parent) = project.parent
                && !by_id.contains_key(&parent)
            {
                return Err(TreeError::MissingParent {
                    id: project.id,
                    parent,
                });
            }
        }

        reject_cycles(&ids, &by_id)?;

        let mut roots = Vec::new();
        let mut children: HashMap<ProjectId, Vec<ProjectId>> = HashMap::new();
        for project in ids.iter().map(|id| &by_id[id]) {
            match project.parent {
                None => roots.push(project.id),
                Some(parent) => children.entry(parent).or_default().push(project.id),
            }
        }

        reject_duplicate_sibling_names(None, &roots, &by_id)?;
        let mut parents: Vec<ProjectId> = children.keys().copied().collect();
        parents.sort_unstable();
        for parent in parents {
            reject_duplicate_sibling_names(Some(parent), &children[&parent], &by_id)?;
        }

        sort_ids(&mut roots, &by_id);
        for kids in children.values_mut() {
            sort_ids(kids, &by_id);
        }

        Ok(Self {
            projects: by_id,
            roots,
            children,
        })
    }

    /// The project with this id, if it is in the tree.
    #[must_use]
    pub fn get(&self, id: ProjectId) -> Option<&Project> {
        self.projects.get(&id)
    }

    /// Root projects, sorted by name and then id.
    #[must_use]
    pub fn roots(&self) -> &[ProjectId] {
        &self.roots
    }

    /// Children of `id`, sorted by name and then id. Empty if `id` is unknown
    /// or has no children.
    #[must_use]
    pub fn children(&self, id: ProjectId) -> &[ProjectId] {
        self.children.get(&id).map_or(&[], Vec::as_slice)
    }

    /// Names from the root to `id`, joined with `/`.
    #[must_use]
    pub fn path(&self, id: ProjectId) -> Option<String> {
        let mut names = Vec::new();
        let mut current = Some(id);
        while let Some(cid) = current {
            let project = self.projects.get(&cid)?;
            names.push(project.name.as_str());
            current = project.parent;
        }
        names.reverse();
        Some(names.join("/"))
    }

    /// Finds a project by path. Each segment is compared like sibling names,
    /// so the match is case-insensitive.
    #[must_use]
    pub fn find_by_path(&self, path: &str) -> Option<ProjectId> {
        if path.is_empty() {
            return None;
        }
        let mut candidates = self.roots.as_slice();
        let mut found = None;
        for segment in path.split('/') {
            if segment.is_empty() {
                return None;
            }
            let id = candidates.iter().copied().find(|&id| {
                self.projects
                    .get(&id)
                    .is_some_and(|p| names_equal(&p.name, segment))
            })?;
            found = Some(id);
            candidates = self.children(id);
        }
        found
    }

    /// Whether `id` or any ancestor is archived. `false` if `id` is unknown.
    #[must_use]
    pub fn is_archived(&self, id: ProjectId) -> bool {
        let mut current = Some(id);
        while let Some(cid) = current {
            let Some(project) = self.projects.get(&cid) else {
                return false;
            };
            if project.archived {
                return true;
            }
            current = project.parent;
        }
        false
    }
}

fn validate_name(project: &Project) -> Result<(), TreeError> {
    let name = &project.name;
    if name.is_empty() || name.trim().is_empty() || name.trim() != name || name.contains('/') {
        return Err(TreeError::InvalidName {
            id: project.id,
            name: name.clone(),
        });
    }
    Ok(())
}

/// Follows parent links once per project: a chain that reaches a project
/// already proven acyclic stops there, so the whole check is linear.
fn reject_cycles(
    ids: &[ProjectId],
    projects: &HashMap<ProjectId, Project>,
) -> Result<(), TreeError> {
    let mut acyclic = HashSet::with_capacity(projects.len());
    let mut chain = HashSet::new();
    for &start in ids {
        let mut current = Some(start);
        while let Some(id) = current {
            if acyclic.contains(&id) {
                break;
            }
            if !chain.insert(id) {
                return Err(TreeError::Cycle(id));
            }
            current = projects.get(&id).and_then(|p| p.parent);
        }
        acyclic.extend(chain.drain());
    }
    Ok(())
}

fn reject_duplicate_sibling_names(
    parent: Option<ProjectId>,
    ids: &[ProjectId],
    projects: &HashMap<ProjectId, Project>,
) -> Result<(), TreeError> {
    let mut seen: HashMap<String, ProjectId> = HashMap::new();
    for &id in ids {
        let name = projects[&id].name.to_lowercase();
        if seen.insert(name.clone(), id).is_some() {
            return Err(TreeError::DuplicateSiblingName { parent, name });
        }
    }
    Ok(())
}

fn sort_ids(ids: &mut [ProjectId], projects: &HashMap<ProjectId, Project>) {
    ids.sort_by(|&a, &b| {
        projects[&a]
            .name
            .cmp(&projects[&b].name)
            .then_with(|| a.cmp(&b))
    });
}

fn names_equal(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

/// Why a [`ProjectTree`] could not be built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeError {
    /// Two projects share this id.
    DuplicateId(ProjectId),
    /// `id` names a parent that is not in the tree.
    MissingParent {
        /// The project whose parent is missing.
        id: ProjectId,
        /// The parent id that is not in the tree.
        parent: ProjectId,
    },
    /// Following parents from this project returns to a project already seen,
    /// including a project that is its own parent.
    Cycle(ProjectId),
    /// The name is empty or blank, has leading or trailing whitespace, or
    /// contains `/`.
    InvalidName {
        /// The project with the invalid name.
        id: ProjectId,
        /// The invalid name.
        name: String,
    },
    /// Two children of `parent` (or two roots, when `parent` is `None`) have
    /// names equal after [`str::to_lowercase`].
    DuplicateSiblingName {
        /// The shared parent, or `None` for roots.
        parent: Option<ProjectId>,
        /// The colliding name, lowercased.
        name: String,
    },
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateId(id) => write!(f, "duplicate project id {id}"),
            Self::MissingParent { id, parent } => {
                write!(f, "project {id} names missing parent {parent}")
            }
            Self::Cycle(id) => write!(f, "project {id} is in a parent cycle"),
            Self::InvalidName { id, name } => {
                write!(f, "project {id} has an invalid name {name:?}")
            }
            Self::DuplicateSiblingName { parent, name } => match parent {
                Some(parent) => {
                    write!(f, "duplicate sibling name {name:?} under project {parent}")
                }
                None => write!(f, "duplicate root name {name:?}"),
            },
        }
    }
}

impl Error for TreeError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn color() -> Color {
        Color::parse("#336699").expect("valid color")
    }

    fn project(id: u64, parent: Option<u64>, name: &str) -> Project {
        Project {
            id: ProjectId::new(id),
            parent: parent.map(ProjectId::new),
            name: name.to_owned(),
            color: color(),
            billable: false,
            archived: false,
        }
    }

    #[test]
    fn project_id_round_trips() {
        let id = ProjectId::new(42);
        assert_eq!(id.get(), 42);
    }

    #[test]
    fn color_parses_either_case_and_displays_lowercase() {
        let color = Color::parse("#AaBbCc").expect("mixed case");
        assert_eq!(color.to_string(), "#aabbcc");
        assert_eq!(Color::parse("#aabbcc").expect("lower"), color);
        assert_eq!("#AABBCC".parse::<Color>().expect("from_str"), color);
    }

    #[test]
    fn color_rejects_missing_hash() {
        assert_eq!(Color::parse("aabbcc"), Err(ColorError::MissingHash));
    }

    #[test]
    fn color_rejects_wrong_length() {
        assert_eq!(Color::parse("#abc"), Err(ColorError::WrongLength));
        assert_eq!(Color::parse("#aabbccdd"), Err(ColorError::WrongLength));
        assert_eq!(Color::parse("#"), Err(ColorError::WrongLength));
        assert_eq!(Color::parse(""), Err(ColorError::MissingHash));
        assert_eq!(Color::parse("#ééé"), Err(ColorError::WrongLength));
    }

    #[test]
    fn color_rejects_invalid_hex_digit() {
        assert_eq!(Color::parse("#gg0000"), Err(ColorError::InvalidHexDigit));
        assert_eq!(Color::parse("#00 000"), Err(ColorError::InvalidHexDigit));
        assert_eq!(Color::parse("#00000é"), Err(ColorError::InvalidHexDigit));
    }

    #[test]
    fn tree_rejects_duplicate_id() {
        let err = ProjectTree::new(vec![project(1, None, "a"), project(1, None, "b")])
            .expect_err("duplicate id");
        assert_eq!(err, TreeError::DuplicateId(ProjectId::new(1)));
    }

    #[test]
    fn tree_rejects_missing_parent() {
        let err = ProjectTree::new(vec![project(1, Some(9), "child")]).expect_err("missing parent");
        assert_eq!(
            err,
            TreeError::MissingParent {
                id: ProjectId::new(1),
                parent: ProjectId::new(9),
            }
        );
    }

    #[test]
    fn tree_rejects_self_parent_cycle() {
        let err = ProjectTree::new(vec![project(1, Some(1), "loop")]).expect_err("self parent");
        assert_eq!(err, TreeError::Cycle(ProjectId::new(1)));
    }

    #[test]
    fn tree_rejects_longer_cycle() {
        let err = ProjectTree::new(vec![project(1, Some(2), "a"), project(2, Some(1), "b")])
            .expect_err("cycle");
        assert!(matches!(err, TreeError::Cycle(_)));
    }

    #[test]
    fn tree_rejects_a_cycle_reached_through_an_acyclic_chain() {
        let err = ProjectTree::new(vec![
            project(1, None, "root"),
            project(2, Some(1), "ok"),
            project(3, Some(4), "tail"),
            project(4, Some(5), "a"),
            project(5, Some(4), "b"),
        ])
        .expect_err("cycle");
        let TreeError::Cycle(id) = err else {
            panic!("expected a cycle, got {err:?}");
        };
        assert!([ProjectId::new(4), ProjectId::new(5)].contains(&id));
    }

    #[test]
    fn tree_rejects_empty_blank_padded_and_slash_names() {
        for name in ["", "   ", " lead", "trail ", "a/b"] {
            let err = ProjectTree::new(vec![project(1, None, name)]).expect_err(name);
            assert_eq!(
                err,
                TreeError::InvalidName {
                    id: ProjectId::new(1),
                    name: name.to_owned(),
                }
            );
        }
    }

    #[test]
    fn tree_rejects_duplicate_sibling_and_root_names() {
        let err = ProjectTree::new(vec![project(1, None, "Acme"), project(2, None, "acme")])
            .expect_err("root names");
        assert_eq!(
            err,
            TreeError::DuplicateSiblingName {
                parent: None,
                name: "acme".to_owned(),
            }
        );

        let err = ProjectTree::new(vec![
            project(1, None, "root"),
            project(2, Some(1), "Child"),
            project(3, Some(1), "child"),
        ])
        .expect_err("sibling names");
        assert_eq!(
            err,
            TreeError::DuplicateSiblingName {
                parent: Some(ProjectId::new(1)),
                name: "child".to_owned(),
            }
        );
    }

    #[test]
    fn tree_reports_the_same_error_for_every_input_order() {
        let cases = [
            (
                vec![
                    project(1, None, "root"),
                    project(3, Some(30), "c"),
                    project(2, Some(20), "b"),
                ],
                TreeError::MissingParent {
                    id: ProjectId::new(2),
                    parent: ProjectId::new(20),
                },
            ),
            (
                vec![
                    project(1, None, "root"),
                    project(5, Some(6), "e"),
                    project(6, Some(5), "f"),
                    project(3, Some(4), "c"),
                    project(4, Some(3), "d"),
                ],
                TreeError::Cycle(ProjectId::new(3)),
            ),
            (
                vec![
                    project(1, None, "one"),
                    project(2, None, "two"),
                    project(5, Some(2), "Dup"),
                    project(6, Some(2), "dup"),
                    project(3, Some(1), "Same"),
                    project(4, Some(1), "same"),
                ],
                TreeError::DuplicateSiblingName {
                    parent: Some(ProjectId::new(1)),
                    name: "same".to_owned(),
                },
            ),
        ];
        for (mut projects, expected) in cases {
            for _ in 0..projects.len() * 8 {
                projects.rotate_left(1);
                let err = ProjectTree::new(projects.clone()).expect_err("invalid tree");
                assert_eq!(err, expected);
            }
        }
    }

    #[test]
    fn same_name_under_different_parents_is_allowed() {
        let tree = ProjectTree::new(vec![
            project(1, None, "a"),
            project(2, None, "b"),
            project(3, Some(1), "shared"),
            project(4, Some(2), "shared"),
        ])
        .expect("distinct parents");
        assert_eq!(tree.path(ProjectId::new(3)).as_deref(), Some("a/shared"));
        assert_eq!(tree.path(ProjectId::new(4)).as_deref(), Some("b/shared"));
    }

    #[test]
    fn lookups_sort_and_resolve_paths() {
        let tree = ProjectTree::new(vec![
            project(2, None, "beta"),
            project(1, None, "alpha"),
            project(4, Some(1), "zeta"),
            project(3, Some(1), "mu"),
        ])
        .expect("valid tree");

        assert_eq!(tree.roots(), &[ProjectId::new(1), ProjectId::new(2)]);
        assert_eq!(
            tree.children(ProjectId::new(1)),
            &[ProjectId::new(3), ProjectId::new(4)]
        );
        assert_eq!(
            tree.get(ProjectId::new(1)).map(|p| p.name.as_str()),
            Some("alpha")
        );
        assert_eq!(tree.path(ProjectId::new(4)).as_deref(), Some("alpha/zeta"));
        assert_eq!(tree.find_by_path("ALPHA/Zeta"), Some(ProjectId::new(4)));
        assert_eq!(tree.find_by_path("missing"), None);
        assert_eq!(tree.path(ProjectId::new(99)), None);
        assert_eq!(tree.children(ProjectId::new(99)), []);
    }

    #[test]
    fn archive_covers_descendants_and_billable_does_not_inherit() {
        let mut root = project(1, None, "root");
        root.archived = true;
        root.billable = true;
        let child = project(2, Some(1), "child");
        let mut grandchild = project(3, Some(2), "grand");
        grandchild.billable = false;
        let tree = ProjectTree::new(vec![root, child, grandchild]).expect("valid");

        assert!(tree.is_archived(ProjectId::new(1)));
        assert!(tree.is_archived(ProjectId::new(2)));
        assert!(tree.is_archived(ProjectId::new(3)));
        assert!(!tree.is_archived(ProjectId::new(99)));
        assert!(tree.get(ProjectId::new(1)).expect("root").billable);
        assert!(!tree.get(ProjectId::new(2)).expect("child").billable);
    }

    #[test]
    fn unarchived_branch_stays_unarchived() {
        let tree = ProjectTree::new(vec![project(1, None, "root"), project(2, Some(1), "child")])
            .expect("valid");
        assert!(!tree.is_archived(ProjectId::new(1)));
        assert!(!tree.is_archived(ProjectId::new(2)));
    }
}
