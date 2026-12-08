//! The versioned request for task T1 (architecture §9): assign one entity to a
//! project.
//!
//! Anything that changes what the model sees (the template, the message layout,
//! the schema, the sampling settings) needs a new [`VERSION`]. The golden request
//! in `eval/tests/golden/` and the tests next to it guard this.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::dataset::{Activity, Group, NEW, NONE, Project};

pub const VERSION: &str = "t1-v1";
const SYSTEM: &str = include_str!("../prompts/t1-v1.txt");

/// Only the longest activities of a group are sent, to bound the prompt.
const MAX_ACTIVITIES: usize = 20;
const MAX_TOKENS: u32 = 512;

#[derive(Serialize)]
struct UserMessage<'a> {
    projects: &'a [Project],
    entity: &'a str,
    activities: Vec<&'a Activity>,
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
/// Window text goes into the user message as JSON strings only (invariant I8).
#[must_use]
pub fn request(model: &str, projects: &[Project], group: &Group) -> Value {
    let mut activities: Vec<&Activity> = group.activities.iter().collect();
    // Stable sort: activities of equal length keep the dataset order.
    activities.sort_by_key(|a| std::cmp::Reverse(a.seconds));
    activities.truncate(MAX_ACTIVITIES);

    let user = json!(UserMessage {
        projects,
        entity: &group.entity,
        activities,
    });

    json!({
        "model": model,
        "temperature": 0,
        "seed": 0,
        "max_tokens": MAX_TOKENS,
        "messages": [
            { "role": "system", "content": SYSTEM },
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
