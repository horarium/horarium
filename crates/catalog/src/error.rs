use std::fmt;

/// Why a profile was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadError {
    pub file: String,
    /// 1-based line in `file`.
    pub line: usize,
    /// Dotted path such as `title.patterns[1]`; empty for the document itself.
    pub field: String,
    pub message: String,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: ", self.file, self.line)?;
        if !self.field.is_empty() {
            write!(f, "{}: ", self.field)?;
        }
        f.write_str(&self.message)
    }
}

impl std::error::Error for LoadError {}

/// One field on which an example and the extraction disagree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldDiff {
    pub name: String,
    pub expected: Option<String>,
    pub actual: Option<String>,
}

/// An example whose extraction differs from its `expect`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchFailure {
    pub file: String,
    pub line: usize,
    /// Index in the `examples` list.
    pub index: usize,
    pub input: String,
    /// The text the patterns saw, after stripping. `None` when no pattern was
    /// tried: the profile does not apply to the input, or it is too long.
    pub matched_against: Option<String>,
    /// Whether the input was longer than
    /// [`MAX_INPUT_BYTES`](crate::MAX_INPUT_BYTES), so no pattern ran.
    pub too_long: bool,
    /// Whether any pattern matched at all.
    pub matched: bool,
    /// For a negative example: the application name that selected the
    /// profile although it must not.
    pub selected_by_name: Option<String>,
    pub diff: Vec<FieldDiff>,
}

impl fmt::Display for MatchFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let show = |value: &Option<String>| match value {
            Some(value) => format!("{value:?}"),
            None => "nothing".to_owned(),
        };
        writeln!(
            f,
            "{}:{}: examples[{}] does not match",
            self.file, self.line, self.index
        )?;
        writeln!(f, "  input:           {:?}", self.input)?;
        if let Some(name) = &self.selected_by_name {
            return write!(
                f,
                "  the application name {name:?} selects the profile, but must not"
            );
        }
        match &self.matched_against {
            Some(text) => {
                write!(f, "  matched against: {text:?}")?;
                if !self.matched {
                    write!(f, "\n  no pattern matched")?;
                }
            }
            None if self.too_long => write!(
                f,
                "  longer than {} bytes: no pattern was tried",
                crate::MAX_INPUT_BYTES
            )?,
            None => write!(
                f,
                "  the profile does not apply: not an http(s) address on one of its `hosts`"
            )?,
        }
        for field in &self.diff {
            write!(
                f,
                "\n  {}: expected {}, got {}",
                field.name,
                show(&field.expected),
                show(&field.actual)
            )?;
        }
        Ok(())
    }
}
