//! Sonlo audio pipeline (`sonlo-audio`).
//!
//! Implements `AudioBackend` from `sonlo-core`. The pipeline qualifies input devices,
//! confirms speech with a rolling 300 ms pre-roll, and tracks playback through cutoff
//! and tail rendering. Raw passthrough skips translated audio and compensates for clock drift.

pub mod capture;
pub mod cutoff;
pub mod devices;
pub mod manifest;
pub mod passthrough;
pub mod platform;
pub mod playback;
pub mod preroll;
pub mod resampler;
pub mod virtual_mic;
pub mod wav;

use std::sync::Arc;

use sonlo_core::safety::SafetyGate;
use sonlo_core::traits::{AudioBackend, AudioDeviceSnapshot, CoreAudioDevice};
use sonlo_core::types::{DeviceManifest, OutputGateMode, SonloError};

/// Real `AudioBackend` implementation backed by `cpal` and the device identity manifest.
pub struct CpalAudioBackend {
    safety_gate: Arc<SafetyGate>,
    manifest: DeviceManifest,
}

impl CpalAudioBackend {
    pub fn new(safety_gate: Arc<SafetyGate>) -> Result<Self, SonloError> {
        let manifest =
            manifest::load_device_manifest().map_err(|e| SonloError::Audio(e.to_string()))?;
        Ok(Self {
            safety_gate,
            manifest,
        })
    }

    pub fn manifest(&self) -> &DeviceManifest {
        &self.manifest
    }
}

impl AudioBackend for CpalAudioBackend {
    fn safety_gate(&self) -> Arc<SafetyGate> {
        Arc::clone(&self.safety_gate)
    }

    fn refresh_devices(&self) -> AudioDeviceSnapshot {
        let raw = devices::enumerate_cpal_input_devices();
        let qualified = devices::qualify_input_devices(&raw, &self.manifest);
        let virtual_mic_ready =
            virtual_mic::inspect_virtual_mic_driver(&self.manifest).tr24_isolation_passed;

        AudioDeviceSnapshot {
            physical_mics: qualified
                .physical_mics
                .into_iter()
                .map(|d| CoreAudioDevice {
                    uid: d.uid,
                    name: d.name,
                    is_default: d.is_default_input,
                })
                .collect(),
            virtual_mic_ready,
            default_mic_loopback: qualified.default_input_error.is_some(),
        }
    }

    fn start_capture_turn(
        &self,
        _press_id: u64,
        safety_gen: u64,
        capture_gen: u64,
    ) -> Result<(), SonloError> {
        self.safety_gate
            .try_open_gate(safety_gen, capture_gen, true, OutputGateMode::Translated)
            .map_err(|_| SonloError::SafetyGateRejected)
    }

    fn abort_downlink_turn(&self, old_turn_gen: u64, new_turn_gen: u64) {
        tracing::debug!(
            old_turn_gen,
            new_turn_gen,
            "audio backend abort_downlink_turn"
        );
        self.safety_gate.close_output_silence();
    }

    fn switch_to_passthrough(
        &self,
        safety_gen: u64,
        capture_gen: u64,
        _anti_reread_watermark_ms: u64,
    ) -> Result<(), SonloError> {
        self.safety_gate
            .try_open_gate(safety_gen, capture_gen, true, OutputGateMode::Passthrough)
            .map_err(|_| SonloError::SafetyGateRejected)
    }

    fn stop_all_audio(&self) {
        self.safety_gate.sync_force_close_all();
    }
}

pub use cutoff::QueuePushResult;
pub use playback::{
    push_tagged_slice, PlaybackBlock, PlaybackCancelTable, PlaybackTag, PushOutcome,
    TaggedPlaybackConsumer, MAX_PLAYBACK_CANCEL_SLOTS, PLAYBACK_BLOCK_SAMPLES,
};
