// SPDX-License-Identifier: GPL-3.0-or-later
/// Parse failures. Messages never carry paths or document content.
#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error("unsupported file type")]
    UnsupportedType,
    #[error("file content does not match its extension")]
    MagicMismatch,
    #[error("file exceeds the size limit")]
    TooLarge,
    #[error("archive exceeds the decompressed size limit")]
    DecompressedTooLarge,
    #[error("corrupt document: {0}")]
    Corrupt(&'static str),
    #[error("file read failed")]
    Io(#[source] std::io::Error),
    #[error("corrupt zip archive")]
    Zip(#[from] zip::result::ZipError),
    #[error("malformed XML")]
    Xml(#[from] quick_xml::Error),
    #[error("document is password-protected")]
    Encrypted,
    /// A Word 97-2004 file under the name of a newer one.
    #[error("document is in the old Word format")]
    OldFormat,
    #[error("PDF library could not be loaded")]
    PdfiumUnavailable,
    #[error("PDF library failed: {0}")]
    Pdfium(&'static str),
    #[error("image could not be decoded")]
    Image,
    #[error("OCR failed")]
    Ocr(#[from] OcrError),
    /// The parse helper died or ran out of memory on this file.
    #[error("parser crashed")]
    Crashed,
    /// The parse helper took longer than the deadline for this file.
    #[error("parser timed out")]
    TimedOut,
    #[error("parse helper could not start")]
    HelperUnavailable(#[source] std::io::Error),
}

/// OCR failures. Messages are fixed, so recognized text never reaches an error.
#[derive(Debug, thiserror::Error)]
pub enum OcrError {
    #[error("image is too large or empty for OCR")]
    BadImage,
    #[error("OCR engine failed: {0}")]
    Engine(&'static str),
}

impl From<pdfium_render::prelude::PdfiumError> for ParseError {
    fn from(e: pdfium_render::prelude::PdfiumError) -> Self {
        use pdfium_render::prelude::{PdfiumError as E, PdfiumInternalError as I};
        match e {
            E::PdfiumLibraryInternalError(I::PasswordError) => Self::Encrypted,
            E::PdfiumLibraryInternalError(I::FormatError) => Self::Corrupt("malformed PDF"),
            E::PdfiumLibraryInternalError(I::SecurityError) => {
                Self::Pdfium("unsupported security handler")
            }
            E::LoadLibraryError(_) | E::PdfiumLibraryBindingsAlreadyInitialized => {
                Self::PdfiumUnavailable
            }
            _ => Self::Pdfium("operation failed"),
        }
    }
}

impl From<image::ImageError> for ParseError {
    fn from(e: image::ImageError) -> Self {
        match e {
            image::ImageError::Limits(_) => Self::TooLarge,
            _ => Self::Image,
        }
    }
}

/// Pipeline failures. Messages never carry paths or document content.
#[derive(Debug, thiserror::Error)]
pub enum PipelineError {
    #[error(transparent)]
    Scope(#[from] crate::security::error::SecurityError),
    #[error("file read failed")]
    Io(#[source] std::io::Error),
    #[error(transparent)]
    Parse(#[from] ParseError),
    #[error("embedding failed")]
    Embed(#[source] crate::rag::error::RagError),
    #[error(transparent)]
    Storage(#[from] crate::storage::error::StorageError),
    #[error("file kept changing during indexing")]
    Unstable,
    #[error("invalid exclude pattern")]
    Exclude(#[source] ignore::Error),
    /// Never indexed and its bytes are only in the cloud; recorded as skipped, not read.
    #[error("file is only in the cloud")]
    CloudOnly,
}

impl PipelineError {
    /// Whether trying again can succeed. A file whose content is corrupt, encrypted, too large,
    /// or of the wrong type fails the same way every time, and so does one that crashed or hung
    /// a parser; reads, OCR, embedding, and storage can fail for a moment.
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Parse(p) => matches!(
                p,
                ParseError::Io(_) | ParseError::Ocr(_) | ParseError::HelperUnavailable(_)
            ),
            Self::Scope(_) | Self::Exclude(_) | Self::CloudOnly => false,
            Self::Io(_) | Self::Embed(_) | Self::Storage(_) | Self::Unstable => true,
        }
    }

    /// Whether a page waiting for OCR failed because of itself, so that reading it again would
    /// fail the same way. After any other error the page must stay queued (ADR-118).
    pub fn is_page_failure(&self) -> bool {
        matches!(self, Self::Parse(p) if !matches!(
            p,
            ParseError::Io(_) | ParseError::HelperUnavailable(_) | ParseError::PdfiumUnavailable
        ))
    }
}

/// Watcher and folder-registration failures. Messages never carry paths.
#[derive(Debug, thiserror::Error)]
pub enum WatchError {
    #[error("folder overlaps a watched folder")]
    Overlap,
    #[error("folder not found")]
    NotFound,
    #[error("folder is not a readable directory")]
    Unreadable,
    #[error(transparent)]
    Storage(#[from] crate::storage::error::StorageError),
    #[error(transparent)]
    Pipeline(#[from] PipelineError),
    #[error("file watcher failed")]
    Notify(#[source] notify::Error),
}
