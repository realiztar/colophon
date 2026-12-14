/// Errors opening or reading a PDF.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not read the file: {0}")]
    Io(#[from] std::io::Error),
    /// Not a PDF, or too damaged to read.
    #[error("invalid PDF: {0}")]
    Invalid(String),
    /// Encrypted with a user password: ask the reader for it and call
    /// [`Pdf::open_with_password`](crate::Pdf::open_with_password).
    #[error("the PDF is protected by a password")]
    PasswordRequired,
    /// The password given doesn't open the PDF.
    #[error("wrong password")]
    WrongPassword,
    /// DRM (a security handler other than the standard password one) or an
    /// encryption method Colophon can't read.
    #[error("unsupported PDF: {0}")]
    Unsupported(String),
    #[error("page {index} out of range (the PDF has {count} pages)")]
    PageOutOfRange { index: usize, count: usize },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
