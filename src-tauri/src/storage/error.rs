// SPDX-License-Identifier: GPL-3.0-or-later
/// Messages never carry paths, keys, or document text.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("database key does not open the database")]
    WrongKey,
    #[error("database exists but its key is missing")]
    KeyMissing,
    #[error("stored database key is malformed")]
    MalformedKey,
    #[error("keychain error (OSStatus {0})")]
    Keychain(i32),
    #[error("system random number generator failed")]
    Rng,
    #[error("database schema version {0} is newer than this app")]
    SchemaTooNew(i64),
    #[error("embedding count or dimension does not match")]
    EmbeddingShape,
    // Only SQLite's error code: its message can quote SQL, and with it a query's terms.
    #[error("database error ({:?})", .0.sqlite_error_code())]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[cfg(test)]
mod tests {
    use super::StorageError;

    #[test]
    fn a_sqlite_error_shows_its_code_but_never_its_message() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE VIRTUAL TABLE t USING fts5(x)")
            .unwrap();
        let e: StorageError = c
            .query_row("SELECT 1 FROM t WHERE t MATCH 'secret:'", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_err()
            .into();
        let shown = e.to_string();
        assert!(shown.starts_with("database error ("), "{shown}");
        assert!(!shown.contains("secret"), "{shown}");
    }
}
