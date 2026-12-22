#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    GrailFileError(#[from] grail_file::Error),
    #[error(transparent)]
    IoError(#[from] std::io::Error),
    #[error(transparent)]
    LmStudioError(#[from] grail_lmstudio::Error),
    #[error("Model not downloaded")]
    ModelNotDownloaded,
    #[error("Other error: {0}")]
    Other(String),
}
