//! Audio device qualification, Aggregate Device recursive anti-loopback check,
//! deterministic channel-0 extraction, and `cpal` physical mic enumeration (TR11 / P0-5).

#[cfg(not(target_os = "macos"))]
use cpal::traits::{DeviceTrait, HostTrait};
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
        false
    }

    pub fn as_str(self) -> &'static str {
        ""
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

pub fn classify_output_route(
    _name: &str,
    _transport_fourcc: Option<u32>,
    _data_source_fourcc: Option<u32>,
    _jack_connected: Option<bool>,
) -> OutputRouteKind {
    OutputRouteKind::Unknown
}

pub fn inspect_default_output_device() -> Option<OutputDeviceInfo> {
    None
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

/// Filters eligible physical microphones, excluding Sonlo main/mirror/box/model devices AND
/// recursively blocking any Aggregate Device containing a Sonlo sub-device (TR11).
pub fn qualify_input_devices(
    devices: &[AudioDeviceInfo],
    manifest: &DeviceManifest,
) -> QualifiedDevices {
    let mut physical_mics = Vec::new();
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

        physical_mics.push(dev.clone());
    }

    QualifiedDevices {
        physical_mics,
        default_input_error,
    }
}

/// Deterministic channel-0 mono extraction (avoids out-of-phase stereo cancellation, TR11).
pub fn extract_channel_zero(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    interleaved.iter().step_by(channels).copied().collect()
}

#[cfg(target_os = "macos")]
mod macos_hal_devices {
    use super::AudioDeviceInfo;
    use core_foundation_sys::array::{CFArrayGetCount, CFArrayGetValueAtIndex, CFArrayRef};
    use core_foundation_sys::base::{CFGetTypeID, CFRelease};
    use core_foundation_sys::string::{
        __CFString, kCFStringEncodingUTF8, CFStringGetCString, CFStringGetLength,
        CFStringGetMaximumSizeForEncoding, CFStringGetTypeID, CFStringRef,
    };
    use coreaudio_sys::{
        kAudioAggregateDevicePropertyActiveSubDeviceList,
        kAudioAggregateDevicePropertyFullSubDeviceList, kAudioDevicePropertyDeviceNameCFString,
        kAudioDevicePropertyDeviceUID, kAudioDevicePropertyStreamConfiguration,
        kAudioDevicePropertyTransportType, kAudioDeviceTransportTypeAggregate,
        kAudioHardwarePropertyDefaultInputDevice, kAudioHardwarePropertyDevices,
        kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyScopeInput, kAudioObjectSystemObject, kAudioObjectUnknown, AudioBuffer,
        AudioBufferList, AudioDeviceID, AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize,
        AudioObjectPropertyAddress,
    };
    use std::ffi::c_void;
    use std::ptr;

    fn cfstring_to_string(cf: CFStringRef) -> Option<String> {
        if cf.is_null() {
            return None;
        }
        // SAFETY: `cf` is verified non-null and points to a valid `CFString` for the call duration.
        unsafe {
            let len = CFStringGetLength(cf);
            let max_size = CFStringGetMaximumSizeForEncoding(len, kCFStringEncodingUTF8) + 1;
            if max_size <= 0 {
                return None;
            }
            let mut buf = vec![0u8; max_size as usize];
            if CFStringGetCString(
                cf,
                buf.as_mut_ptr().cast::<i8>(),
                max_size,
                kCFStringEncodingUTF8,
            ) != 0
            {
                let nul = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                String::from_utf8(buf[..nul].to_vec()).ok()
            } else {
                None
            }
        }
    }

    fn get_cfstring_property(device_id: AudioDeviceID, selector: u32) -> Option<String> {
        if device_id == kAudioObjectUnknown {
            return None;
        }
        let addr = AudioObjectPropertyAddress {
            mSelector: selector,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut cf_str: CFStringRef = ptr::null();
        let mut size = std::mem::size_of::<CFStringRef>() as u32;
        // SAFETY: `addr`, `size`, and `cf_str` are valid stack pointers matching the `CFStringRef`
        // property layout returned by CoreAudio for string selectors.
        let status = unsafe {
            AudioObjectGetPropertyData(
                device_id,
                ptr::from_ref(&addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut size),
                ptr::from_mut(&mut cf_str).cast::<c_void>(),
            )
        };
        if status != 0 || cf_str.is_null() {
            return None;
        }
        let result = cfstring_to_string(cf_str);
        // SAFETY: `cf_str` is a non-null CoreFoundation object retained for us by CoreAudio.
        unsafe { CFRelease(cf_str.cast::<c_void>()) };
        result
    }

    fn get_device_uid(device_id: AudioDeviceID) -> Option<String> {
        get_cfstring_property(device_id, kAudioDevicePropertyDeviceUID)
    }

    fn get_device_name(device_id: AudioDeviceID) -> Option<String> {
        get_cfstring_property(device_id, kAudioDevicePropertyDeviceNameCFString)
    }

    fn get_default_input_device_id() -> AudioDeviceID {
        let addr = AudioObjectPropertyAddress {
            mSelector: kAudioHardwarePropertyDefaultInputDevice,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut dev_id: AudioDeviceID = kAudioObjectUnknown;
        let mut size = std::mem::size_of::<AudioDeviceID>() as u32;
        // SAFETY: `addr`, `size`, and `dev_id` are valid stack pointers matching `AudioDeviceID`.
        let status = unsafe {
            AudioObjectGetPropertyData(
                kAudioObjectSystemObject,
                ptr::from_ref(&addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut size),
                ptr::from_mut(&mut dev_id).cast::<c_void>(),
            )
        };
        if status == 0 {
            dev_id
        } else {
            kAudioObjectUnknown
        }
    }

    fn list_device_ids() -> Vec<AudioDeviceID> {
        let addr = AudioObjectPropertyAddress {
            mSelector: kAudioHardwarePropertyDevices,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut size: u32 = 0;
        // SAFETY: `addr` and `size` are valid stack pointers for querying the system device list size.
        let status = unsafe {
            AudioObjectGetPropertyDataSize(
                kAudioObjectSystemObject,
                ptr::from_ref(&addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut size),
            )
        };
        if status != 0 || size == 0 {
            return Vec::new();
        }
        let count = (size as usize) / std::mem::size_of::<AudioDeviceID>();
        let mut ids = vec![0u32; count];
        // SAFETY: `ids` has capacity for `count` `AudioDeviceID` elements matching `size` bytes.
        let status = unsafe {
            AudioObjectGetPropertyData(
                kAudioObjectSystemObject,
                ptr::from_ref(&addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut size),
                ids.as_mut_ptr().cast::<c_void>(),
            )
        };
        if status != 0 {
            return Vec::new();
        }
        let returned_count = ((size as usize) / std::mem::size_of::<AudioDeviceID>()).min(count);
        ids.truncate(returned_count);
        ids
    }

    fn get_input_channel_count(device_id: AudioDeviceID) -> u32 {
        const {
            assert!(std::mem::align_of::<AudioBufferList>() <= std::mem::align_of::<u64>());
        }
        let header_size = std::mem::offset_of!(AudioBufferList, mBuffers);
        let addr = AudioObjectPropertyAddress {
            mSelector: kAudioDevicePropertyStreamConfiguration,
            mScope: kAudioObjectPropertyScopeInput,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut size: u32 = 0;
        // SAFETY: `addr` and `size` are valid stack pointers for querying stream configuration size.
        let status = unsafe {
            AudioObjectGetPropertyDataSize(
                device_id,
                ptr::from_ref(&addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut size),
            )
        };
        if status != 0 || (size as usize) < header_size {
            return 0;
        }
        let alloc_bytes = (size as usize).max(std::mem::size_of::<AudioBufferList>());
        let words = alloc_bytes.div_ceil(std::mem::size_of::<u64>());
        let mut raw = vec![0u64; words];
        let raw_bytes = raw.len() * std::mem::size_of::<u64>();
        // SAFETY: `raw` is 8-byte aligned (>= `align_of::<AudioBufferList>()`) and holds at least
        // `size` bytes for CoreAudio to populate.
        let status = unsafe {
            AudioObjectGetPropertyData(
                device_id,
                ptr::from_ref(&addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut size),
                raw.as_mut_ptr().cast::<c_void>(),
            )
        };
        let returned = size as usize;
        if status != 0 || returned < header_size || returned > raw_bytes {
            return 0;
        }
        let max_bufs = (returned - header_size) / std::mem::size_of::<AudioBuffer>();
        let abl_ptr = raw.as_ptr().cast::<AudioBufferList>();
        // SAFETY: `abl_ptr` is 8-byte aligned and points to `returned >= header_size` initialized
        // bytes; using raw pointer projection avoids creating `&AudioBufferList` over the flexible array.
        let num_bufs = unsafe { ptr::addr_of!((*abl_ptr).mNumberBuffers).read() } as usize;
        if num_bufs == 0 || num_bufs > max_bufs {
            return 0;
        }
        // SAFETY: `num_bufs <= max_bufs` guarantees `num_bufs` `AudioBuffer` elements lie strictly
        // inside the initialized `returned` byte range starting at `mBuffers`.
        let buffers = unsafe {
            let bufs_ptr = ptr::addr_of!((*abl_ptr).mBuffers).cast::<AudioBuffer>();
            std::slice::from_raw_parts(bufs_ptr, num_bufs)
        };
        buffers.iter().map(|b| b.mNumberChannels).sum()
    }

    fn is_aggregate_device(device_id: AudioDeviceID) -> bool {
        let addr = AudioObjectPropertyAddress {
            mSelector: kAudioDevicePropertyTransportType,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut transport: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: `addr`, `size`, and `transport` are valid stack pointers matching `u32`.
        let status = unsafe {
            AudioObjectGetPropertyData(
                device_id,
                ptr::from_ref(&addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut size),
                ptr::from_mut(&mut transport).cast::<c_void>(),
            )
        };
        status == 0 && transport == kAudioDeviceTransportTypeAggregate
    }

    fn get_aggregate_sub_device_uids(device_id: AudioDeviceID) -> Vec<String> {
        let mut uids = Vec::new();
        let addr = AudioObjectPropertyAddress {
            mSelector: kAudioAggregateDevicePropertyFullSubDeviceList,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut cf_array: CFArrayRef = ptr::null();
        let mut size = std::mem::size_of::<CFArrayRef>() as u32;
        // SAFETY: `addr`, `size`, and `cf_array` are valid stack pointers matching the `CFArrayRef`
        // output property layout for `kAudioAggregateDevicePropertyFullSubDeviceList`.
        let status = unsafe {
            AudioObjectGetPropertyData(
                device_id,
                ptr::from_ref(&addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut size),
                ptr::from_mut(&mut cf_array).cast::<c_void>(),
            )
        };
        if status == 0 && !cf_array.is_null() {
            // SAFETY: `cf_array` is a non-null `CFArray` owned by us; each element is type-checked
            // against `CFStringGetTypeID()` before conversion.
            unsafe {
                let count = CFArrayGetCount(cf_array);
                let string_type_id = CFStringGetTypeID();
                for i in 0..count {
                    let elem = CFArrayGetValueAtIndex(cf_array, i);
                    if !elem.is_null() && CFGetTypeID(elem) == string_type_id {
                        if let Some(uid) = cfstring_to_string(elem.cast::<__CFString>()) {
                            uids.push(uid);
                        }
                    }
                }
                CFRelease(cf_array.cast::<c_void>());
            }
        }

        if !uids.is_empty() {
            return uids;
        }

        // Fallback to active sub-device ID list if full list was unavailable
        let active_addr = AudioObjectPropertyAddress {
            mSelector: kAudioAggregateDevicePropertyActiveSubDeviceList,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut active_size: u32 = 0;
        // SAFETY: `active_addr` and `active_size` are valid stack pointers for size query.
        let status = unsafe {
            AudioObjectGetPropertyDataSize(
                device_id,
                ptr::from_ref(&active_addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut active_size),
            )
        };
        if status != 0 || active_size == 0 {
            return uids;
        }
        let count = (active_size as usize) / std::mem::size_of::<AudioDeviceID>();
        let mut sub_ids = vec![0u32; count];
        // SAFETY: `sub_ids` has capacity for `count` `AudioDeviceID` elements matching `active_size`.
        let status = unsafe {
            AudioObjectGetPropertyData(
                device_id,
                ptr::from_ref(&active_addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut active_size),
                sub_ids.as_mut_ptr().cast::<c_void>(),
            )
        };
        if status == 0 {
            let returned =
                ((active_size as usize) / std::mem::size_of::<AudioDeviceID>()).min(count);
            for &sub_id in &sub_ids[..returned] {
                if let Some(uid) = get_device_uid(sub_id) {
                    uids.push(uid);
                }
            }
        }
        uids
    }

    pub fn enumerate_input_devices() -> Vec<AudioDeviceInfo> {
        let default_input_id = get_default_input_device_id();
        let mut devices = Vec::new();

        for dev_id in list_device_ids() {
            if get_input_channel_count(dev_id) == 0 {
                continue;
            }
            let Some(uid) = get_device_uid(dev_id) else {
                continue;
            };
            let name = get_device_name(dev_id).unwrap_or_else(|| uid.clone());
            let is_default_input =
                default_input_id != kAudioObjectUnknown && dev_id == default_input_id;
            let is_aggregate = is_aggregate_device(dev_id);
            let sub_device_uids = if is_aggregate {
                get_aggregate_sub_device_uids(dev_id)
            } else {
                Vec::new()
            };

            devices.push(AudioDeviceInfo {
                uid,
                name,
                is_default_input,
                is_aggregate,
                sub_device_uids,
            });
        }
        devices
    }
}

/// Enumerates system input devices:
/// - On macOS: queries `CoreAudio` HAL directly so real device UIDs, Aggregate Device transport
///   type, and sub-device UID trees are populated for TR11 recursive loopback protection.
/// - On other platforms: falls back to `cpal`.
pub fn enumerate_cpal_input_devices() -> Vec<AudioDeviceInfo> {
    #[cfg(target_os = "macos")]
    {
        macos_hal_devices::enumerate_input_devices()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let host = cpal::default_host();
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
    }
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

    /// [TC-AUD-004] [TR11] [F1-AC2]
    #[test]
    fn qualify_devices_blocks_self_default_nested_and_cyclic_aggregates_and_extracts_ch0() {
        let manifest = test_manifest();

        // 1. Default input points directly to Sonlo Virtual Mic -> DefaultPointsToSelfVirtualMic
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

        // 2. Two-level nested Aggregate Device + cyclic Aggregate Device terminate safely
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
        // OuterAgg and InnerAgg excluded; clean cyclic pair terminates without stack overflow
        assert!(!q2
            .physical_mics
            .iter()
            .any(|d| d.uid == "OuterAgg" || d.uid == "InnerAgg"));
        assert_eq!(q2.physical_mics.len(), 2);

        // 3. extract_channel_zero across mono (1ch), stereo (2ch), and quad (4ch)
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
