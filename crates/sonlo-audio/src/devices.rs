//! Input enumeration, recursive loopback detection, channel-zero extraction, and output routing.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

use sonlo_core::types::DeviceManifest;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputRouteKind {
    BuiltInSpeaker,
    ExternalSpeaker,
    Headphones,
    Virtual,
    Unknown,
}

impl OutputRouteKind {
    pub fn is_speaker_output(self) -> bool {
        matches!(self, Self::BuiltInSpeaker | Self::ExternalSpeaker)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::BuiltInSpeaker => "built_in_speaker",
            Self::ExternalSpeaker => "external_speaker",
            Self::Headphones => "headphones",
            Self::Virtual => "virtual",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputDeviceInfo {
    pub uid: String,
    pub name: String,
    pub transport_type: Option<String>,
    pub data_source: Option<String>,
    pub jack_connected: Option<bool>,
    pub route_kind: OutputRouteKind,
}

/// Classifies an output from its transport and the available headphone or speaker signals.
pub fn classify_output_route(
    name: &str,
    transport_fourcc: Option<u32>,
    data_source_fourcc: Option<u32>,
    jack_connected: Option<bool>,
) -> OutputRouteKind {
    use OutputRouteKind::{BuiltInSpeaker, ExternalSpeaker, Headphones, Unknown, Virtual};

    let name = name.to_lowercase();
    let name_has = |keywords: &[&str]| keywords.iter().any(|keyword| name.contains(keyword));
    let basic_headphones = ["headphone", "headset", "earbud", "earpod"];
    let speaker_keywords = ["speaker", "homepod", "soundbar"];
    let jack_or_headphones = || jack_connected == Some(true) || name_has(&basic_headphones);
    let extended_headphones = || jack_or_headphones() || name_has(&["airpods", "buds", "iem"]);

    match transport_fourcc.map(u32::to_be_bytes).as_ref() {
        Some(b"bltn")
            if data_source_fourcc == Some(u32::from_be_bytes(*b"hdpn")) || jack_or_headphones() =>
        {
            Headphones
        }
        Some(b"bltn") => BuiltInSpeaker,
        Some(b"blue" | b"blea") if name_has(&speaker_keywords) => ExternalSpeaker,
        Some(b"blue" | b"blea") => Headphones,
        Some(b"virt" | b"grup" | b"fgrp") => Virtual,
        Some(b"hdmi" | b"dprt" | b"airp" | b"thun" | b"pci " | b"eavb" | b"usb ") => {
            if extended_headphones() {
                Headphones
            } else {
                ExternalSpeaker
            }
        }
        _ if extended_headphones() => Headphones,
        _ if name_has(&speaker_keywords) || name_has(&["monitor", "display"]) => ExternalSpeaker,
        _ if name_has(&["virtual", "blackhole", "loopback"]) => Virtual,
        _ => Unknown,
    }
}

/// Inspects the current system default output. Devices can omit optional route properties.
pub fn inspect_default_output_device() -> Option<OutputDeviceInfo> {
    crate::platform::inspect_default_output_device()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub uid: String,
    pub name: String,
    pub is_default_input: bool,
    pub is_aggregate: bool,
    pub sub_device_uids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceQualificationError {
    DefaultPointsToSelfVirtualMic { device_uid: String },
    LoopbackAggregateDetected { device_uid: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualifiedDevices {
    pub physical_mics: Vec<AudioDeviceInfo>,
    reliable_uids: HashSet<String>,
    pub default_input_error: Option<DeviceQualificationError>,
}

fn is_sonlo_uid(uid: &str, name: &str, manifest: &DeviceManifest) -> bool {
    uid == manifest.main_device_uid
        || uid == manifest.mirror_device_uid
        || uid == manifest.box_uid
        || uid == manifest.model_uid
        || name == manifest.visible_device_name
        || name == manifest.hidden_writer_name
}

fn contains_sonlo_recursive(
    dev: &AudioDeviceInfo,
    all_devices: &[AudioDeviceInfo],
    manifest: &DeviceManifest,
    visited: &mut HashSet<String>,
) -> bool {
    if !visited.insert(dev.uid.clone()) {
        return false;
    }
    if is_sonlo_uid(&dev.uid, &dev.name, manifest) {
        return true;
    }
    for sub_uid in &dev.sub_device_uids {
        if sub_uid == &manifest.main_device_uid
            || sub_uid == &manifest.mirror_device_uid
            || sub_uid == &manifest.box_uid
            || sub_uid == &manifest.model_uid
        {
            return true;
        }
        if let Some(sub_dev) = all_devices.iter().find(|d| &d.uid == sub_uid) {
            if contains_sonlo_recursive(sub_dev, all_devices, manifest, visited) {
                return true;
            }
        }
    }
    false
}

impl QualifiedDevices {
    pub fn uid_reliable(&self, uid: &str) -> bool {
        self.reliable_uids.contains(uid)
    }
}

/// Excludes Sonlo devices and any aggregate that contains one, even through nested aggregates.
pub fn qualify_input_devices(
    devices: &[AudioDeviceInfo],
    manifest: &DeviceManifest,
) -> QualifiedDevices {
    qualify_with_uid_support(devices, manifest, cfg!(target_os = "macos"))
}

pub(crate) fn qualify_with_uid_support(
    devices: &[AudioDeviceInfo],
    manifest: &DeviceManifest,
    stable_uids: bool,
) -> QualifiedDevices {
    let mut physical_mics = Vec::new();
    let mut reliable_uids = HashSet::new();
    let mut default_input_error = None;

    for dev in devices {
        let is_self = is_sonlo_uid(&dev.uid, &dev.name, manifest);
        if is_self {
            if dev.is_default_input {
                default_input_error =
                    Some(DeviceQualificationError::DefaultPointsToSelfVirtualMic {
                        device_uid: dev.uid.clone(),
                    });
            }
            continue;
        }

        if dev.is_aggregate {
            let mut visited = HashSet::new();
            if contains_sonlo_recursive(dev, devices, manifest, &mut visited) {
                if dev.is_default_input {
                    default_input_error =
                        Some(DeviceQualificationError::LoopbackAggregateDetected {
                            device_uid: dev.uid.clone(),
                        });
                }
                continue;
            }
        }

        if stable_uids
            && !dev.uid.trim().is_empty()
            && devices.iter().filter(|other| other.uid == dev.uid).count() == 1
        {
            reliable_uids.insert(dev.uid.clone());
        }
        physical_mics.push(dev.clone());
    }

    QualifiedDevices {
        physical_mics,
        reliable_uids,
        default_input_error,
    }
}

/// Uses only channel zero to avoid cancellation when stereo channels are out of phase.
pub fn extract_channel_zero(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    interleaved.iter().step_by(channels).copied().collect()
}

/// Enumerates inputs through the macOS Core Audio HAL to obtain device UIDs, transport
/// types, and aggregate membership for loopback checks. Other platforms use `cpal`.
pub fn enumerate_cpal_input_devices() -> Vec<AudioDeviceInfo> {
    crate::platform::enumerate_input_devices()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_manifest() -> DeviceManifest {
        DeviceManifest {
            schema_version: 1,
            license: "GPL-3.0-only".into(),
            upstream_repo: "https://github.com/ExistentialAudio/BlackHole.git".into(),
            upstream_commit: "6008d295ff00c8b57412a23564619963f4ecbeac".into(),
            driver_version: "0.1.0".into(),
            plugin_bundle_id: "dev.sonlo.virtualmic.driver".into(),
            driver_name: "SonloVirtualMic".into(),
            visible_device_name: "Sonlo Virtual Mic".into(),
            hidden_writer_name: "Sonlo Virtual Mic Writer".into(),
            main_device_uid: "SonloVirtualMic_UID".into(),
            mirror_device_uid: "SonloVirtualMic_2_UID".into(),
            box_uid: "SonloVirtualMic_UID".into(),
            model_uid: "SonloVirtualMic_ModelUID".into(),
            expected_visible_count: 1,
            channels: 2,
            isolation_mode: "visible_readonly_mic_plus_hidden_writer".into(),
            duplex_fallback_allowed: false,
            binary_sha256: "TEST".into(),
        }
    }

    /// [TC-AUD-004]
    #[test]
    fn qualify_devices_blocks_self_default_nested_and_cyclic_aggregates_and_extracts_ch0() {
        let manifest = test_manifest();

        let direct_self = vec![
            AudioDeviceInfo {
                uid: "BuiltInMic".into(),
                name: "Built-In Mic".into(),
                is_default_input: false,
                is_aggregate: false,
                sub_device_uids: vec![],
            },
            AudioDeviceInfo {
                uid: manifest.main_device_uid.clone(),
                name: manifest.visible_device_name.clone(),
                is_default_input: true,
                is_aggregate: false,
                sub_device_uids: vec![],
            },
        ];
        let q1 = qualify_input_devices(&direct_self, &manifest);
        assert_eq!(q1.physical_mics.len(), 1);
        assert_eq!(
            q1.default_input_error,
            Some(DeviceQualificationError::DefaultPointsToSelfVirtualMic {
                device_uid: manifest.main_device_uid.clone(),
            })
        );

        let nested_and_cyclic = vec![
            AudioDeviceInfo {
                uid: "OuterAgg".into(),
                name: "Outer Aggregate".into(),
                is_default_input: true,
                is_aggregate: true,
                sub_device_uids: vec!["InnerAgg".into()],
            },
            AudioDeviceInfo {
                uid: "InnerAgg".into(),
                name: "Inner Aggregate".into(),
                is_default_input: false,
                is_aggregate: true,
                sub_device_uids: vec![manifest.mirror_device_uid.clone()],
            },
            AudioDeviceInfo {
                uid: "CycleA".into(),
                name: "Cycle A".into(),
                is_default_input: false,
                is_aggregate: true,
                sub_device_uids: vec!["CycleB".into()],
            },
            AudioDeviceInfo {
                uid: "CycleB".into(),
                name: "Cycle B".into(),
                is_default_input: false,
                is_aggregate: true,
                sub_device_uids: vec!["CycleA".into()],
            },
        ];
        let q2 = qualify_input_devices(&nested_and_cyclic, &manifest);
        assert_eq!(
            q2.default_input_error,
            Some(DeviceQualificationError::LoopbackAggregateDetected {
                device_uid: "OuterAgg".into(),
            })
        );
        assert!(!q2
            .physical_mics
            .iter()
            .any(|d| d.uid == "OuterAgg" || d.uid == "InnerAgg"));
        assert_eq!(q2.physical_mics.len(), 2);

        assert_eq!(extract_channel_zero(&[0.1, 0.2], 1), vec![0.1, 0.2]);
        assert_eq!(
            extract_channel_zero(&[0.5, -0.5, 0.3, -0.3], 2),
            vec![0.5, 0.3]
        );
        assert_eq!(
            extract_channel_zero(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0], 4),
            vec![1.0, 5.0]
        );
    }
}
