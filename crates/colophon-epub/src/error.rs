/// Errors opening or reading an EPUB.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not read the file: {0}")]
    Io(#[from] std::io::Error),
    /// The archive or its package document is malformed.
    #[error("invalid EPUB: {0}")]
    Invalid(String),
    /// The book is encrypted with a DRM scheme. Colophon only opens DRM-free books.
    #[error("the book is protected with DRM ({scheme})")]
    DrmProtected { scheme: String },
    /// The passphrase does not open this Readium LCP book (see [`crate::Book::open_lcp`]).
    #[error("wrong passphrase for this Readium LCP book")]
    WrongPassphrase,
    #[error("resource not found in the EPUB: {0}")]
    MissingResource(String),
    #[error("malformed XML in {path}: {message}")]
    Xml { path: String, message: String },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
