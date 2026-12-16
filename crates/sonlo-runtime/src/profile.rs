//! Local encrypted voice profiles and managed recording tasks.
mod envelope;
mod lease;
mod quality;
mod store;

pub use envelope::*;
pub use lease::*;
pub use quality::*;
pub use store::*;

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("CatalogUnreadable")]
    CatalogUnreadable,
    #[error("CatalogChanged")]
    CatalogChanged,
    #[error("NameEmpty")]
    NameEmpty,
    #[error("NameDuplicate")]
    NameDuplicate,
    #[error("CleanupPending")]
    CleanupPending,
    #[error("KeyRequired")]
    KeyRequired,
    #[error("Cancelled")]
    Cancelled,
    #[error("SessionActive")]
    SessionActive,

    #[error("invalid profile or task identifier")]
    InvalidId,
    #[error("invalid profile key")]
    InvalidKey,
    #[error("secure random generation failed")]
    Random,
    #[error("profile missing")]
    Missing,
    #[error("incompatible voice profile")]
    IncompatibleVersion,
    #[error("corrupt profile envelope")]
    CorruptEnvelope,
    #[error("profile authentication failed")]
    AuthenticationFailed,
    #[error("invalid profile index")]
    Index(#[from] serde_json::Error),
    #[error("profile storage unavailable")]
    Io(#[from] std::io::Error),
}

mod names;
pub use names::*;

#[cfg(test)]
mod faults;
