//! Platform-specific audio backend abstraction and capability detection.

use serde::{Deserialize, Serialize};

/// Acoustic echo cancellation capability exposed by the active OS audio backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformAecCapability {
    MacOsVoiceProcessingIo,
    WindowsWasapiAec,
    None,
}

/// Reports the hardware/OS AEC capability supported by the current target platform.
pub fn current_aec_capability() -> PlatformAecCapability {
    #[cfg(target_os = "macos")]
    {
        PlatformAecCapability::MacOsVoiceProcessingIo
    }
    #[cfg(not(target_os = "macos"))]
    {
        PlatformAecCapability::None
    }
}
