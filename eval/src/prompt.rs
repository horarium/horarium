//! The versioned request for task T1 (architecture §9): assign one entity to a
//! project.
//!
//! Anything that changes what the model sees (the template, the message layout,
//! the schema, the sampling settings) needs a new [`VERSION`]. The golden request
//! in `eval/tests/golden/` and the tests next to it guard this.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::dataset::{Activity, Day, Group, NEW, NONE, Project};

pub const VERSION: &str = "t1-v2";
/// The system prompt of a request without examples.
const SYSTEM: &str = include_str!("../prompts/t1-v2.txt");
/// The system prompt of a request with examples.
const SYSTEM_WITH_EXAMPLES: &str = include_str!("../prompts/t1-v2-examples.txt");

/// Only the longest activities of a group are sent, to bound the prompt.
const MAX_ACTIVITIES: usize = 20;
/// Fewer for an example: there are up to K of them for every project.
const MAX_EXAMPLE_ACTIVITIES: usize = 3;
const MAX_TOKENS: u32 = 512;

#[derive(Serialize)]
struct UserMessage<'a> {
    projects: &'a [Project],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    examples: Vec<ExampleMessage<'a>>,
    entity: &'a str,
    activities: Vec<&'a Activity>,
}

#[derive(Serialize)]
struct ExampleMessage<'a> {
    project: &'a str,
    entity: &'a str,
    activities: Vec<&'a Activity>,
}

/// The `limit` longest activities of a group, longest first.
fn longest(group: &Group, limit: usize) -> Vec<&Activity> {
    let mut activities: Vec<&Activity> = group.activities.iter().collect();
    // Stable sort: activities of equal length keep the dataset order.
    activities.sort_by_key(|a| std::cmp::Reverse(a.seconds));
    activities.truncate(limit);
    activities
}

/// Up to `per_project` labeled groups for every project, to show the model.
///
/// `earlier` holds the days before the scored one, oldest first, and nothing
/// else: whatever is passed here can reach the prompt with its gold label. For
/// each project the group with the scored `entity` comes first, then the most
/// recent days, and within a day the longest groups. An entity is taken once
/// per project, from its most recent day. Groups labeled [`NONE`] or [`NEW`]
/// belong to no project and are never examples.
#[must_use]
pub fn examples<'a>(
    projects: &[Project],
    earlier: &'a [Day],
    entity: &str,
    per_project: usize,
) -> Vec<&'a Group> {
    if per_project == 0 {
        return Vec::new();
    }
    let mut newest_first: Vec<&Group> = Vec::new();
    for day in earlier.iter().rev() {
        let mut groups: Vec<&Group> = day.groups.iter().collect();
        groups.sort_by_key(|g| std::cmp::Reverse(g.seconds()));
        newest_first.extend(groups);
    }
    // Stable sort: the rest stays newest first.
    newest_first.sort_by_key(|g| g.entity != entity);

    let mut chosen = Vec::new();
    for project in projects {
        let mut entities = HashSet::new();
        chosen.extend(
            newest_first
                .iter()
                .copied()
                .filter(|g| g.gold == project.id && entities.insert(g.entity.as_str()))
                .take(per_project),
        );
    }
    chosen
}

/// The values the `project` field may take.
#[must_use]
pub fn choices(projects: &[Project]) -> Vec<&str> {
    projects
        .iter()
        .map(|p| p.id.as_str())
        .chain([NONE, NEW])
        .collect()
}

/// The JSON schema the answer must satisfy. [`parse_answer`] enforces the same.
#[must_use]
pub fn schema(projects: &[Project]) -> Value {
    json!({
        "type": "object",
        "properties": {
            "project": { "type": "string", "enum": choices(projects) },
            "confidence": { "type": "number", "minimum": 0, "maximum": 1 }
        },
        "required": ["project", "confidence"],
        "additionalProperties": false
    })
}

/// The body of a `/v1/chat/completions` request.
///
/// Window text, of the group and of the [`examples`], goes into the user message
/// as JSON strings only (invariant I8).
#[must_use]
pub fn request(model: &str, projects: &[Project], examples: &[&Group], group: &Group) -> Value {
    let system = if examples.is_empty() {
        SYSTEM
    } else {
        SYSTEM_WITH_EXAMPLES
    };
    let user = json!(UserMessage {
        projects,
        examples: examples
            .iter()
            .map(|g| ExampleMessage {
                project: &g.gold,
                entity: &g.entity,
                activities: longest(g, MAX_EXAMPLE_ACTIVITIES),
            })
            .collect(),
        entity: &group.entity,
        activities: longest(group, MAX_ACTIVITIES),
    });

    json!({
        "model": model,
        "temperature": 0,
        "seed": 0,
        "max_tokens": MAX_TOKENS,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user.to_string() }
        ],
        "response_format": {
            "type": "json_schema",
            "json_schema": { "name": "assignment", "strict": true, "schema": schema(projects) }
        }
    })
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub project: String,
    pub confidence: f64,
}

/// Parses the message content and validates it against [`schema`].
///
/// # Errors
///
/// Returns why the content does not satisfy the schema. The reason never quotes
/// the content.
pub fn parse_answer(content: &str, projects: &[Project]) -> Result<Answer, &'static str> {
    // serde would also build the struct from an array, which the schema forbids.
    if !content.trim_start().starts_with('{') {
        return Err("content is not a JSON object");
    }
    let answer: Answer =
        serde_json::from_str(content).map_err(|_| "content does not match the schema")?;
    if !choices(projects).contains(&answer.project.as_str()) {
        return Err("project is not one of the allowed values");
    }
    if !(0.0..=1.0).contains(&answer.confidence) {
        return Err("confidence is outside 0..=1");
    }
    Ok(answer)
}
