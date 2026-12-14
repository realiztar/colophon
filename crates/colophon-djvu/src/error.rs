/// Errors opening or reading a DjVu document.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not read the file: {0}")]
    Io(#[from] std::io::Error),
    /// Not a DjVu file, or too damaged to read.
    #[error("invalid DjVu: {0}")]
    Invalid(String),
    /// An indirect document (an index file and one file per page) given as
    /// bytes, or one whose page files can't be read next to the index.
    #[error("indirect DjVu: {0}")]
    Indirect(String),
    #[error("page {index} out of range (the document has {count} pages)")]
    PageOutOfRange { index: usize, count: usize },
    /// A page that can't be decoded.
    #[error("could not render page {index}: {reason}")]
    Render { index: usize, reason: String },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
