//! Fallback CPAL audio backend for platforms without a native virtual microphone or AEC driver.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait};
use sonlo_core::types::{DeviceManifest, SonloError};

use crate::devices::{classify_output_route, AudioDeviceInfo, OutputDeviceInfo};
use crate::platform::{with_cpal_host, VirtualMicWriterBackend};
use crate::virtual_mic::{LoopbackVerificationReport, VirtualMicDriverInspection};

pub(crate) fn inspect_default_output_device() -> Option<OutputDeviceInfo> {
    with_cpal_host(|host| {
        let name = host.default_output_device()?.name().ok()?;
        Some(OutputDeviceInfo {
            uid: name.clone(),
            route_kind: classify_output_route(&name, None, None, None),
            name,
            transport_type: None,
            data_source: None,
            jack_connected: None,
        })
    })
    .ok()
    .flatten()
}

pub(crate) fn enumerate_input_devices() -> Vec<AudioDeviceInfo> {
    with_cpal_host(|host| {
        let default_name = host.default_input_device().and_then(|d| d.name().ok());

        let Ok(devs) = host.input_devices() else {
            return Vec::new();
        };

        devs.filter_map(|d| {
            let name = d.name().ok()?;
            let is_default_input = default_name.as_deref() == Some(name.as_str());
            Some(AudioDeviceInfo {
                uid: name.clone(),
                name,
                is_default_input,
                is_aggregate: false,
                sub_device_uids: Vec::new(),
            })
        })
        .collect()
    })
    .unwrap_or_default()
}

pub(crate) fn inspect_virtual_mic(manifest: &DeviceManifest) -> VirtualMicDriverInspection {
    VirtualMicDriverInspection {
        visible_mic_uid: manifest.main_device_uid.clone(),
        hidden_writer_uid: manifest.mirror_device_uid.clone(),
        visible_mic_in_public_list: false,
        hidden_writer_excluded_from_public_list: true,
        visible_mic_device_id: None,
        visible_mic_input_channels: 0,
        visible_mic_output_channels: 0,
        hidden_writer_device_id: None,
        hidden_writer_input_channels: 0,
        hidden_writer_output_channels: 0,
        hidden_writer_sample_rate: None,
        default_input_uid: None,
        default_output_uid: None,
        default_hijacked: false,
        tr24_isolation_passed: false,
    }
}

pub(crate) fn run_virtual_mic_loopback(
    _manifest: &DeviceManifest,
    _input_mono: &[f32],
    _input_sample_rate: u32,
    _monitor_speakers: bool,
) -> Result<LoopbackVerificationReport, SonloError> {
    Err(SonloError::Audio(
        "virtual mic loopback is not supported on this platform".into(),
    ))
}

#[cfg(not(feature = "mock-manifest"))]
pub(crate) fn default_manifest_relative_paths() -> &'static [&'static str] {
    &["drivers/macos-blackhole/generated/device-manifest.json"]
}

pub(crate) struct LiveVirtualMicWriter;

impl VirtualMicWriterBackend for LiveVirtualMicWriter {
    fn try_start(
        _manifest: &DeviceManifest,
        _flush_epoch: &Arc<AtomicU64>,
        _draining: &Arc<AtomicBool>,
        _underruns: &Arc<AtomicUsize>,
    ) -> Result<Option<(Self, u32, ringbuf::HeapProd<f32>)>, SonloError> {
        Ok(None)
    }
}
