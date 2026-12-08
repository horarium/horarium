//! The HTTP side: one request to an OpenAI-compatible server on this machine.

use std::net::IpAddr;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ureq::Agent;
use ureq::http::Uri;

use crate::dataset::Project;
use crate::prompt::{Answer, parse_answer};

const MAX_RESPONSE_BYTES: u64 = 1 << 20;

/// Why a request produced no usable answer. An error is never read as "none".
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum RequestError {
    /// No complete HTTP response: refused connection, timeout and the like.
    Transport(String),
    /// The server answered with a status other than 200.
    HttpStatus(u16),
    /// The response is not a chat completion or breaks the schema.
    InvalidResponse(&'static str),
}

#[derive(Deserialize)]
struct Completion {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    finish_reason: Option<String>,
    message: Message,
}

#[derive(Deserialize)]
struct Message {
    content: Option<String>,
}

pub struct Client {
    agent: Agent,
    url: String,
}

impl Client {
    /// `endpoint` is the server's base URL, for example `http://127.0.0.1:8080`.
    ///
    /// Datasets may hold real activity data, which must not leave the computer
    /// (invariant I1). Therefore only loopback addresses are accepted, proxy
    /// variables are ignored and redirects are not followed.
    ///
    /// # Errors
    ///
    /// Rejects anything that is not a plain HTTP URL on the loopback interface.
    pub fn new(endpoint: &str, timeout: Duration) -> Result<Self, String> {
        let base = endpoint.trim_end_matches('/');
        let uri: Uri = base
            .parse()
            .map_err(|e| format!("invalid endpoint {endpoint:?}: {e}"))?;
        if uri.scheme_str() != Some("http") || uri.query().is_some() || base.contains(['#', '@']) {
            return Err(format!(
                "the endpoint must look like http://127.0.0.1:8080, got {endpoint:?}"
            ));
        }
        let host = uri.host().unwrap_or_default();
        // `Uri` accepts a port such as `80800`, and the client would then use 80.
        let after_host = uri
            .authority()
            .and_then(|a| a.as_str().strip_prefix(host))
            .unwrap_or_default();
        if !after_host.is_empty() && uri.port_u16().is_none() {
            return Err(format!("invalid port in endpoint {endpoint:?}"));
        }
        let literal = host.trim_start_matches('[').trim_end_matches(']');
        let loopback =
            host == "localhost" || literal.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
        if !loopback {
            return Err(format!(
                "the endpoint must be on this machine (127.0.0.1, [::1] or localhost), got {host:?}"
            ));
        }

        let agent = Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(timeout))
            .build()
            .into();
        Ok(Self {
            agent,
            url: format!("{base}/v1/chat/completions"),
        })
    }

    /// Sends one request and validates the answer.
    ///
    /// # Errors
    ///
    /// See [`RequestError`].
    pub fn ask(&self, request: &Value, projects: &[Project]) -> Result<Answer, RequestError> {
        let transport = |e: ureq::Error| RequestError::Transport(e.to_string());
        let mut response = self
            .agent
            .post(&self.url)
            .content_type("application/json")
            .send(request.to_string())
            .map_err(transport)?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(RequestError::HttpStatus(status));
        }
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_RESPONSE_BYTES)
            .read_to_string()
            .map_err(|e| match e {
                // The server did answer 200; what it sent is unusable.
                ureq::Error::BodyExceedsLimit(_) => {
                    RequestError::InvalidResponse("body is larger than 1 MiB")
                }
                ureq::Error::Io(io) if io.kind() == std::io::ErrorKind::InvalidData => {
                    RequestError::InvalidResponse("body is not UTF-8")
                }
                other => transport(other),
            })?;

        let invalid = RequestError::InvalidResponse;
        let completion: Completion =
            serde_json::from_str(&body).map_err(|_| invalid("body is not a chat completion"))?;
        let choice = completion
            .choices
            .into_iter()
            .next()
            .ok_or_else(|| invalid("no choices"))?;
        if choice.finish_reason.as_deref() == Some("length") {
            return Err(invalid("answer was cut off at max_tokens"));
        }
        let content = choice
            .message
            .content
            .ok_or_else(|| invalid("no message content"))?;
        parse_answer(&content, projects).map_err(invalid)
    }
}
