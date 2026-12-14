/// Errors opening, installing or reading a dictionary.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not read the file: {0}")]
    Io(#[from] std::io::Error),
    /// A dictionary file is malformed.
    #[error("invalid dictionary: {0}")]
    Invalid(String),
    /// A file the dictionary needs is missing, or an archive holds no dictionary.
    #[error("not found: {0}")]
    NotFound(String),
    /// An archive format Colophon can't unpack.
    #[error("unsupported archive: {0}")]
    Unsupported(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
