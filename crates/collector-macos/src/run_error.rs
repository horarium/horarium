use std::fmt;
use std::io;

/// Why a run of the probe stopped. It is built and tested on every platform;
/// only the macOS run returns it.
#[derive(Debug)]
pub enum RunError {
    /// A record could not be turned into JSON.
    Serialise(serde_json::Error),
    /// Standard output cannot be written.
    Write(io::Error),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Serialise(error) => write!(f, "cannot serialise a record: {error}"),
            Self::Write(error) => write!(f, "cannot write the output: {error}"),
        }
    }
}

impl std::error::Error for RunError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Serialise(error) => Some(error),
            Self::Write(error) => Some(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serialisation_and_writing_have_their_own_messages() {
        let json = serde_json::from_str::<u8>("x").unwrap_err();
        let message = RunError::Serialise(json).to_string();
        assert!(
            message.starts_with("cannot serialise a record: "),
            "{message}"
        );

        let message = RunError::Write(io::Error::other("full")).to_string();
        assert_eq!(message, "cannot write the output: full");
    }
}
