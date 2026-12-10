// SPDX-License-Identifier: GPL-3.0-or-later
use serde::Serialize;

/// IPC boundary error. Messages must never contain paths, file names, queries, or document text.
#[derive(Debug, Clone, Serialize, thiserror::Error)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[error("{code:?}: {message}")]
pub struct AppError {
    pub code: ErrorCode,
    pub message: String,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    NotImplemented,
    Internal,
    /// The embedding model is not installed or failed its checks, so search is off.
    ModelMissing,
    SearchFailed,
    /// The picked folder equals, contains, or is inside a watched folder.
    FolderOverlap,
    FolderNotFound,
    FolderUnreadable,
    /// The result's file was moved or deleted, or is no longer inside its folder.
    SourceNotFound,
    /// The result's file is over the 200 MiB the viewer reads.
    SourceTooLarge,
    /// The citation could not be put on the clipboard.
    ClipboardFailed,
    /// The quick-search shortcut could not be parsed.
    ShortcutInvalid,
    /// Another app holds the quick-search shortcut.
    ShortcutUnavailable,
    /// A model download was refused or stopped because Air-Gap mode is on.
    AirGapEnabled,
    /// A downloaded or imported model file does not match its catalog sha256.
    HashMismatch,
    /// The model id, or the imported file, is not in the built-in catalog.
    NotInCatalog,
    DownloadCancelled,
    DownloadFailed,
    /// Allowed hours are out of range, or start and end are the same.
    ScheduleInvalid,
    /// A line of the exclude patterns is not a gitignore pattern.
    ExcludePatternInvalid,
    /// No update public key is configured, so updates cannot be verified.
    UpdaterNotConfigured,
    /// The update has no valid signature from the configured key for the announced version.
    UpdateSignatureInvalid,
    UpdateFailed,
    /// The diagnostics zip could not be written.
    DiagnosticsFailed,
    /// The index DB or its keychain key could not be deleted.
    DeleteFailed,
    /// The answer model is not installed.
    LlmMissing,
    /// The question was cancelled, or replaced by a newer one.
    AnswerCancelled,
    AnswerFailed,
    /// A snapshot name is empty, longer than 80 characters, or has quotes.
    SnapshotNameInvalid,
    /// Compare was given fewer than 2 or more than 5 documents, or one twice.
    CompareDocsInvalid,
    /// A pack passphrase is shorter than 12 characters.
    PackPassphraseTooShort,
    /// The passphrase does not open this pack.
    PackPassphraseWrong,
    /// The file is damaged, truncated, or not a pack.
    PackCorrupt,
    /// The pack was made by a newer format version.
    PackVersionUnsupported,
    /// The pack is over 16 MiB or 100 items.
    PackTooLarge,
    /// A pack request has no chunks or more than 100, or a title or note over its limit.
    PackRequestInvalid,
}

impl AppError {
    pub fn internal(message: &str) -> Self {
        Self {
            code: ErrorCode::Internal,
            message: message.into(),
        }
    }

    pub fn model_missing() -> Self {
        Self {
            code: ErrorCode::ModelMissing,
            message: "embedding model is not available".into(),
        }
    }

    pub fn llm_missing() -> Self {
        Self {
            code: ErrorCode::LlmMissing,
            message: "answer model is not installed".into(),
        }
    }

    pub fn not_implemented() -> Self {
        Self {
            code: ErrorCode::NotImplemented,
            message: "not implemented".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_snake_case_code() {
        let v = serde_json::to_value(AppError::not_implemented()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"code": "not_implemented", "message": "not implemented"})
        );
        assert_eq!(
            serde_json::to_value(ErrorCode::Internal).unwrap(),
            "internal"
        );
    }
}
