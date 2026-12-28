//! Grouping: the unit the rest of the system decides on, one group per entity
//! or per application without one (`docs/architecture.md` §7 "Tables" and §9
//! "Cascade").

use std::cmp::Reverse;
use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

use horarium_model::EntityKey;

use crate::Activity;

/// What an activity is grouped by.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum GroupKey {
    /// The entity key of an activity that has one.
    Entity(EntityKey),
    /// The bundle id of the application of an activity without an entity key.
    App(String),
}

impl fmt::Display for GroupKey {
    /// The string form of the entity key, or the bundle id.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Entity(key) => write!(f, "{key}"),
            Self::App(bundle_id) => f.write_str(bundle_id),
        }
    }
}

/// The activities that share one [`GroupKey`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    /// What the activities share.
    pub key: GroupKey,
    /// The sum of the durations of the activities' spans. It saturates at the
    /// largest `Duration`.
    pub duration: Duration,
    /// Indices into the slice given to [`group`], sorted by the start of the
    /// activity, then its end (the index breaks a remaining tie). Never empty.
    pub activities: Vec<usize>,
}

/// Groups activities by entity key, or by application when they have none.
///
/// An activity with an entity key is never in an [`GroupKey::App`] group, and
/// activities of one application without a key share one group. The caller
/// chooses the range (a day, a week); the function does not cut by date. Every
/// input activity is in exactly one group.
///
/// The result is ordered by total duration, longest first, then by the string
/// form of the key (an entity key's text, or the bundle id), then with an
/// entity group before an application group, so the output is deterministic.
#[must_use]
pub fn group(activities: &[Activity]) -> Vec<Group> {
    let mut slots: HashMap<GroupKey, usize> = HashMap::new();
    let mut groups: Vec<Group> = Vec::new();
    for (index, activity) in activities.iter().enumerate() {
        let key = activity.entity.clone().map_or_else(
            || GroupKey::App(activity.app.bundle_id.clone()),
            GroupKey::Entity,
        );
        let slot = if let Some(&slot) = slots.get(&key) {
            slot
        } else {
            slots.insert(key.clone(), groups.len());
            groups.push(Group {
                key,
                duration: Duration::ZERO,
                activities: Vec::new(),
            });
            groups.len() - 1
        };
        let group = &mut groups[slot];
        group.duration = group.duration.saturating_add(activity.span.duration());
        group.activities.push(index);
    }
    for group in &mut groups {
        group.activities.sort_by_key(|&index| {
            let span = &activities[index].span;
            (span.start().instant(), span.end(), index)
        });
    }
    groups.sort_by_cached_key(|group| {
        (
            Reverse(group.duration),
            group.key.to_string(),
            matches!(group.key, GroupKey::App(_)),
        )
    });
    groups
}
