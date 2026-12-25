use thiserror::Error;

#[derive(Debug, Error)]
pub enum VaultError {
    #[error("failed to open KDBX database: {0}")]
    Open(#[from] keepass::error::DatabaseOpenError),

    #[error("failed to save KDBX database: {0}")]
    Save(#[from] keepass::error::DatabaseSaveError),

    #[error("{0}")]
    UnsupportedVersion(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("entry not found: {0}")]
    EntryNotFound(uuid::Uuid),

    #[error("group not found: {0}")]
    GroupNotFound(uuid::Uuid),

    #[error("attachment not found: {0}")]
    AttachmentNotFound(String),

    #[error("failed to move entry: {0}")]
    MoveEntry(String),

    #[error("failed to merge databases: {0}")]
    Merge(String),

    /// Another app rewrote the vault file, and it can't be read with the current credentials
    /// (e.g. its master password was changed elsewhere). The file is left untouched.
    #[error(
        "the vault file was changed by another app and can't be opened with the current master \
         password or key file ({0}); it was not overwritten"
    )]
    ExternalChangeUnreadable(String),

    /// The file kept changing while saving; nothing was overwritten.
    #[error("the vault file kept changing while saving; it was not overwritten, try again")]
    ExternalChangeRace,

    #[error("config error: {0}")]
    Config(String),

    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error(transparent)]
    Import(#[from] crate::import::ImportError),
}

pub type Result<T> = std::result::Result<T, VaultError>;
