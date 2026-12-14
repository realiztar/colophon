/// Errors converting a book to EPUB.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not read the file: {0}")]
    Io(#[from] std::io::Error),
    /// The file is damaged, empty, or not in the format it claims.
    #[error("unreadable {format} file: {message}")]
    Unreadable { format: &'static str, message: String },
    /// A format, or a variant of one, that the converter does not handle.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// The book is encrypted with a DRM scheme. Colophon only opens DRM-free books.
    #[error("the book is protected with DRM ({scheme})")]
    DrmProtected { scheme: String },
}

impl Error {
    pub(crate) fn unreadable(format: &'static str, message: impl Into<String>) -> Self {
        Self::Unreadable { format, message: message.into() }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
