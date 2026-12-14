/// Errors opening or reading a comic.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not read the file: {0}")]
    Io(#[from] std::io::Error),
    /// A format or archive feature Colophon can't read (unknown format, RAR
    /// without the `cbr` feature, solid RAR 4, encrypted archives...).
    #[error("unsupported comic: {0}")]
    Unsupported(String),
    /// The archive is damaged or not what its extension says.
    #[error("invalid comic archive: {0}")]
    Invalid(String),
    /// The comic has no image pages.
    #[error("the comic has no pages")]
    NoPages,
    #[error("page {index} out of range (the comic has {count} pages)")]
    PageOutOfRange { index: usize, count: usize },
    /// The page is not an image Colophon can decode.
    #[error("could not decode page {index}: {message}")]
    Decode { index: usize, message: String },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
