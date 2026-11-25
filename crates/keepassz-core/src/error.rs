use thiserror::Error;

#[derive(Debug, Error)]
pub enum VaultError {
    #[error("failed to open KDBX database: {0}")]
    Open(#[from] keepass::error::DatabaseOpenError),

    #[error("failed to save KDBX database: {0}")]
    Save(#[from] keepass::error::DatabaseSaveError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("entry not found: {0}")]
    EntryNotFound(uuid::Uuid),
}

pub type Result<T> = std::result::Result<T, VaultError>;
