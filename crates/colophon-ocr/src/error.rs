/// Errors downloading the models, loading them or recognizing a page.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not read or write the models: {0}")]
    Io(#[from] std::io::Error),
    /// The models aren't in the folder: call
    /// [`download_models`](crate::download_models) first (after asking the
    /// reader).
    #[error("the OCR models are not downloaded")]
    ModelsMissing,
    /// The server couldn't be reached or the transfer broke off.
    #[error("could not download {file}: {message}")]
    Download { file: &'static str, message: String },
    /// A downloaded file isn't the one expected: damaged on the way, or
    /// changed on the server. Nothing was kept.
    #[error("{file} is not the expected model (SHA-256 {actual})")]
    Checksum { file: &'static str, actual: String },
    /// The progress callback of a download or a recognition asked to stop.
    #[error("cancelled")]
    Cancelled,
    /// A model file that ocrs or RTen can't use.
    #[error("could not load the OCR model {file}: {message}")]
    Model { file: &'static str, message: String },
    #[error("text recognition failed: {0}")]
    Recognition(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
