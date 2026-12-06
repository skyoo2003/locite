// SPDX-License-Identifier: GPL-3.0-or-later
use crate::security::error::SecurityError;

/// Messages never carry paths, document text, or queries.
#[derive(Debug, thiserror::Error)]
pub enum RagError {
    #[error("unknown embedding model")]
    UnknownModel,
    #[error("model config is malformed")]
    Config(#[source] serde_json::Error),
    #[error("model file {0} does not match its catalog sha256")]
    HashMismatch(&'static str),
    #[error("model file read failed")]
    Io(#[source] std::io::Error),
    #[error("model path is outside the models folder")]
    Scope(#[from] SecurityError),
    #[error("model failed")]
    Model(#[from] candle_core::Error),
    // Fixed message: tokenizer errors can quote their input.
    #[error("tokenizer failed")]
    Tokenizer,
    #[error("model load panicked")]
    LoadPanicked,
    #[error("embedding count or dimension does not match")]
    EmbeddingShape,
    #[error(transparent)]
    Storage(#[from] crate::storage::error::StorageError),
    // Fixed message: llama.cpp errors can quote paths or prompt text.
    #[error("answer model failed")]
    Llm,
    #[error("answer cancelled")]
    Cancelled,
    /// A newer typed search started or the deadline passed; not a failure.
    #[error("rerank stopped")]
    RerankStopped,
    #[error("document is gone or its folder is off")]
    DocumentGone,
}

/// Messages never carry paths, URLs, or hosts.
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("model is not in the catalog")]
    UnknownModel,
    #[error("downloads are off while Air-Gap mode is on")]
    AirGapEnabled,
    #[error("this model is already downloading")]
    Busy,
    #[error("download cancelled")]
    Cancelled,
    #[error("file does not match the catalog sha256")]
    HashMismatch,
    #[error("file matches no catalog entry")]
    NotInCatalog,
    #[error("download ended before the whole file arrived")]
    Incomplete,
    #[error("server answered HTTP {0}")]
    Http(u16),
    #[error(transparent)]
    Net(crate::net::error::NetError),
    #[error("model file write failed")]
    Io(#[from] std::io::Error),
    #[error("model path is outside the models folder")]
    Scope(#[from] SecurityError),
}

impl From<crate::net::error::NetError> for ModelError {
    fn from(e: crate::net::error::NetError) -> Self {
        match e {
            crate::net::error::NetError::Blocked(SecurityError::AirGapEnabled) => {
                Self::AirGapEnabled
            }
            e => Self::Net(e),
        }
    }
}

/// A zip that does not parse is a damaged kit, like a file whose hash does not match.
impl From<zip::result::ZipError> for ModelError {
    fn from(e: zip::result::ZipError) -> Self {
        match e {
            zip::result::ZipError::Io(e) => Self::Io(e),
            _ => Self::HashMismatch,
        }
    }
}

/// Evidence pack errors (ADR-050). Messages never carry pack content or paths.
#[derive(Debug, thiserror::Error)]
pub enum PackError {
    #[error("passphrase is shorter than 12 characters")]
    PassphraseTooShort,
    #[error("wrong passphrase")]
    WrongPassphrase,
    /// Tampered, truncated, not an age file, a bad tar or JSON, a count mismatch, extra entries.
    #[error("pack is damaged or not a pack")]
    Corrupt,
    #[error("pack format version {0} is not supported")]
    UnsupportedVersion(u32),
    #[error("pack is larger than 16 MiB")]
    TooLarge,
    #[error("a pack holds 1 to 100 items")]
    TooManyItems,
    #[error("sensitive details could not be checked")]
    Pii,
}
