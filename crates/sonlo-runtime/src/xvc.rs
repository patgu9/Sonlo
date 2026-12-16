//! Verified local voice runtime and isolated worker protocol.
mod manifest;
mod prepare;
mod protocol;
mod supervisor;

pub use manifest::*;
pub use prepare::*;
pub use protocol::*;
pub use supervisor::*;

#[cfg(test)]
pub(crate) static RUNTIME_ACCESSES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
