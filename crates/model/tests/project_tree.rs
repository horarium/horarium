//! Properties of [`ProjectTree`] over generated forests.

use horarium_model::{Color, Project, ProjectId, ProjectTree};
use proptest::prelude::*;

fn color() -> Color {
    Color::parse("#112233").expect("valid color")
}

/// A forest of `n` projects. Project `i` (1-based id) is a root or a child of
/// some earlier project, so every generated list is a valid tree: unique ids,
/// parents that exist, and no cycles. Names are unique in the whole forest, so
/// sibling names cannot collide.
fn forests() -> impl Strategy<Value = Vec<Project>> {
    (1..12_usize).prop_flat_map(|n| {
        let parents = (0..n).map(|i| {
            if i == 0 {
                Just(None).boxed()
            } else {
                prop_oneof![Just(None), (0..i).prop_map(Some)].boxed()
            }
        });
        let archived = prop::collection::vec(any::<bool>(), n);
        let billable = prop::collection::vec(any::<bool>(), n);
        (parents.collect::<Vec<_>>(), archived, billable).prop_map(
            move |(parents, archived, billable)| {
                (0..n)
                    .map(|i| Project {
                        id: ProjectId::new((i as u64) + 1),
                        parent: parents[i].map(|p| ProjectId::new((p as u64) + 1)),
                        name: format!("p{i}"),
                        color: color(),
                        billable: billable[i],
                        archived: archived[i],
                    })
                    .collect()
            },
        )
    })
}

fn descendants(tree: &ProjectTree, id: ProjectId) -> Vec<ProjectId> {
    let mut out = Vec::new();
    let mut stack: Vec<ProjectId> = tree.children(id).to_vec();
    while let Some(child) = stack.pop() {
        out.push(child);
        stack.extend(tree.children(child).iter().copied());
    }
    out
}

proptest! {
    #[test]
    fn generated_forests_are_accepted_and_paths_round_trip(projects in forests()) {
        let tree = ProjectTree::new(projects.clone()).expect("generated forest is a tree");
        for project in &projects {
            let path = tree.path(project.id).expect("every id is in the tree");
            prop_assert_eq!(tree.find_by_path(&path), Some(project.id));
            if project.archived {
                for descendant in descendants(&tree, project.id) {
                    prop_assert!(tree.is_archived(descendant));
                }
            }
        }
    }

    #[test]
    fn input_order_does_not_change_lookups(
        (projects, shuffled) in forests()
            .prop_flat_map(|projects| (Just(projects.clone()), Just(projects).prop_shuffle())),
    ) {
        let tree = ProjectTree::new(projects.clone()).expect("generated forest is a tree");
        let other = ProjectTree::new(shuffled).expect("shuffled forest is a tree");
        prop_assert_eq!(tree.roots(), other.roots());
        for project in &projects {
            prop_assert_eq!(tree.children(project.id), other.children(project.id));
            prop_assert_eq!(tree.path(project.id), other.path(project.id));
        }
    }
}
