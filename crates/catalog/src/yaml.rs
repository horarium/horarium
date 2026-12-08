//! A small YAML tree that remembers line numbers.
//!
//! Profiles are third-party data, so only what the format needs is accepted:
//! one document made of mappings, sequences and scalars. Anchors, aliases and
//! tags are rejected, and nesting is limited.

use saphyr_parser::{Event, Parser, ScalarStyle, Span};

const MAX_DEPTH: usize = 8;

#[derive(Debug)]
pub(crate) struct Node {
    pub line: usize,
    pub value: Value,
}

#[derive(Debug)]
pub(crate) enum Value {
    /// `plain` is true for an unquoted scalar, which YAML may read as a
    /// number, a boolean or null.
    Scalar {
        text: String,
        plain: bool,
    },
    Seq(Vec<Node>),
    Map(Vec<(Key, Node)>),
}

#[derive(Debug)]
pub(crate) struct Key {
    pub line: usize,
    pub name: String,
}

/// A line and a message.
pub(crate) type Failure = (usize, String);

type Events<'a> = Parser<'a, saphyr_parser::StrInput<'a>>;

fn next<'a>(events: &mut Events<'a>) -> Result<(Event<'a>, Span), Failure> {
    match events.next() {
        Some(Ok(item)) => Ok(item),
        Some(Err(error)) => Err((
            error.marker().line(),
            format!("invalid YAML: {}", error.info()),
        )),
        None => Err((1, "invalid YAML: unexpected end of file".to_owned())),
    }
}

pub(crate) fn parse(text: &str) -> Result<Node, Failure> {
    let mut events = Parser::new_from_str(text);
    let mut root = None;
    loop {
        let (event, span) = next(&mut events)?;
        match event {
            Event::StreamEnd => break,
            Event::StreamStart | Event::DocumentStart(_) | Event::DocumentEnd | Event::Nothing => {}
            event => {
                if root.is_some() {
                    return Err((span.start.line(), "expected a single document".to_owned()));
                }
                root = Some(node(&mut events, event, span, 0)?);
            }
        }
    }
    root.ok_or_else(|| (1, "the file is empty".to_owned()))
}

fn node<'a>(
    events: &mut Events<'a>,
    event: Event<'a>,
    span: Span,
    depth: usize,
) -> Result<Node, Failure> {
    let line = span.start.line();
    let fail = |message: &str| Err((line, message.to_owned()));
    if depth > MAX_DEPTH {
        return fail("nesting is too deep");
    }
    let value = match event {
        Event::Alias(_) => return fail("aliases are not allowed"),
        Event::Scalar(text, style, anchor, tag) => {
            if anchor != 0 || tag.is_some() {
                return fail("anchors and tags are not allowed");
            }
            Value::Scalar {
                text: text.into_owned(),
                plain: style == ScalarStyle::Plain,
            }
        }
        Event::SequenceStart(anchor, tag) => {
            if anchor != 0 || tag.is_some() {
                return fail("anchors and tags are not allowed");
            }
            let mut items = Vec::new();
            loop {
                let (event, span) = next(events)?;
                if event == Event::SequenceEnd {
                    break;
                }
                items.push(node(events, event, span, depth + 1)?);
            }
            Value::Seq(items)
        }
        Event::MappingStart(anchor, tag) => {
            if anchor != 0 || tag.is_some() {
                return fail("anchors and tags are not allowed");
            }
            let mut entries: Vec<(Key, Node)> = Vec::new();
            loop {
                let (event, span) = next(events)?;
                if event == Event::MappingEnd {
                    break;
                }
                let key = node(events, event, span, depth + 1)?;
                let Value::Scalar { text: name, .. } = key.value else {
                    return Err((key.line, "a key must be a plain name".to_owned()));
                };
                if entries.iter().any(|(existing, _)| existing.name == name) {
                    return Err((key.line, format!("duplicate key `{name}`")));
                }
                let (event, span) = next(events)?;
                let value = node(events, event, span, depth + 1)?;
                entries.push((
                    Key {
                        line: key.line,
                        name,
                    },
                    value,
                ));
            }
            Value::Map(entries)
        }
        _ => return fail("invalid YAML"),
    };
    Ok(Node { line, value })
}

/// Whether the YAML core schema reads an unquoted scalar as something other
/// than a string. The loader rejects those so that it agrees with editors that
/// validate against `catalog/schema.json`.
pub(crate) fn is_non_string(text: &str) -> bool {
    if matches!(
        text,
        "" | "~"
            | "null"
            | "Null"
            | "NULL"
            | "true"
            | "True"
            | "TRUE"
            | "false"
            | "False"
            | "FALSE"
    ) {
        return true;
    }
    if let Some(hex) = text.strip_prefix("0x") {
        return !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    if let Some(octal) = text.strip_prefix("0o") {
        return !octal.is_empty() && octal.bytes().all(|b| (b'0'..=b'7').contains(&b));
    }
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    if matches!(
        unsigned,
        ".inf" | ".Inf" | ".INF" | ".nan" | ".NaN" | ".NAN"
    ) {
        return true;
    }
    // Rust also parses "inf" and "nan", which YAML reads as strings.
    unsigned.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        && unsigned.parse::<f64>().is_ok()
}
