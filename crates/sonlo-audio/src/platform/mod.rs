//! Platform-specific audio backend abstraction and capability detection.

use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sonlo_core::types::{DeviceManifest, SonloError};

#[cfg(target_os = "macos")]
pub(crate) mod macos;
#[cfg(not(target_os = "macos"))]
pub(crate) mod unsupported;

#[cfg(target_os = "macos")]
use macos as active;
#[cfg(not(target_os = "macos"))]
use unsupported as active;

/// Same boot-relative clock as the macOS hotkey sender, excluding sleep.
pub fn host_monotonic_ns() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: time is a writable timespec and CLOCK_UPTIME_RAW is a Darwin clock.
        if unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &raw mut time) } != 0 {
            return None;
        }
        u64::try_from(time.tv_sec)
            .ok()?
            .checked_mul(1_000_000_000)?
            .checked_add(u64::try_from(time.tv_nsec).ok()?)
    }
    #[cfg(not(target_os = "macos"))]
    None
}

/// Acoustic echo cancellation capability exposed by the active OS audio backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformAecCapability {
    MacOsVoiceProcessingIo,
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

pub(crate) trait VirtualMicWriterBackend: Sized {
    fn device_id(&self) -> Option<u32> {
        None
    }

    fn try_start(
        manifest: &DeviceManifest,
        table: &Arc<crate::PlaybackCancelTable>,
        draining: &Arc<AtomicBool>,
        underruns: &Arc<AtomicUsize>,
    ) -> Result<Option<(Self, u32, ringbuf::HeapProd<crate::PlaybackBlock>)>, SonloError>;
}

#[cfg(not(feature = "mock-manifest"))]
pub(crate) use active::default_manifest_relative_paths;
pub(crate) use active::{
    enumerate_input_devices, inspect_default_output_device, inspect_virtual_mic,
    run_virtual_mic_loopback, LiveVirtualMicWriter,
};
