//! Platform-specific audio backend abstraction and capability detection.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sonlo_core::types::{DeviceManifest, SonloError};

#[cfg(target_os = "macos")]
pub(crate) mod macos;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(crate) mod unsupported;
#[cfg(target_os = "windows")]
pub(crate) mod windows;

#[cfg(target_os = "macos")]
use macos as active;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use unsupported as active;
#[cfg(target_os = "windows")]
use windows as active;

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

/// Internal seam implemented by each OS backend to optionally start a live virtual-mic writer.
pub(crate) trait VirtualMicWriterBackend: Sized {
    fn try_start(
        manifest: &DeviceManifest,
        flush_epoch: &Arc<AtomicU64>,
        draining: &Arc<AtomicBool>,
        underruns: &Arc<AtomicUsize>,
    ) -> Result<Option<(Self, u32, ringbuf::HeapProd<f32>)>, SonloError>;
}

#[cfg(not(feature = "mock-manifest"))]
pub(crate) use active::default_manifest_relative_paths;
pub(crate) use active::{
    enumerate_input_devices, inspect_default_output_device, inspect_virtual_mic,
    run_virtual_mic_loopback, LiveVirtualMicWriter,
};
