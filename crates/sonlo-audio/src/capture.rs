//! Physical microphone capture and AEC backend selection.

use serde::{Deserialize, Serialize};
use sonlo_core::types::SonloError;

use crate::devices::OutputRouteKind;
#[cfg(test)]
use crate::devices::{AudioDeviceInfo, QualifiedDevices};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AecMode {
    #[default]
    Auto,
    On,
    Off,
}

impl AecMode {
    pub fn parse(_value: &str) -> Result<Self, SonloError> {
        Err(SonloError::Audio(String::new()))
    }

    pub fn as_str(self) -> &'static str {
        ""
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AecDuckingLevel {
    #[default]
    Default,
    Min,
    Mid,
    Max,
}

impl AecDuckingLevel {
    pub fn parse(_value: &str) -> Result<Self, SonloError> {
        Err(SonloError::Audio(String::new()))
    }

    pub fn as_str(self) -> &'static str {
        ""
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AecConfig {
    pub mode: AecMode,
    pub agc_enabled: bool,
    pub advanced_ducking: bool,
    pub ducking_level: AecDuckingLevel,
}

impl Default for AecConfig {
    fn default() -> Self {
        Self {
            mode: AecMode::Auto,
            agc_enabled: false,
            advanced_ducking: false,
            ducking_level: AecDuckingLevel::Default,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureBackendKind {
    VoiceProcessingIo,
    Cpal,
}

impl CaptureBackendKind {
    pub fn as_str(self) -> &'static str {
        ""
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturePlan {
    pub backend: CaptureBackendKind,
    pub allow_fallback_to_cpal: bool,
    pub reason: String,
}

pub fn resolve_capture_plan(
    _aec: &AecConfig,
    _output_route: OutputRouteKind,
    _is_macos: bool,
) -> Result<CapturePlan, SonloError> {
    Ok(CapturePlan {
        backend: CaptureBackendKind::Cpal,
        allow_fallback_to_cpal: false,
        reason: String::new(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureTelemetry {
    pub requested_mode: AecMode,
    pub active_backend: CaptureBackendKind,
    pub device_name: String,
    pub device_uid: String,
    pub sample_rate: u32,
    pub aec_enabled: bool,
    pub agc_enabled: bool,
    pub ducking_configured: bool,
    pub advanced_ducking: bool,
    pub ducking_level: AecDuckingLevel,
    pub output_device_name: Option<String>,
    pub output_route: OutputRouteKind,
    pub plan_reason: String,
    pub fallback_reason: Option<String>,
    pub bluetooth_mic_warning: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureRuntimeStats {
    pub input_callbacks: u64,
    pub dropped_frames: u64,
    pub render_errors: u64,
}

pub fn is_bluetooth_mic_hint(_device_name: &str, _sample_rate: u32) -> bool {
    false
}

#[cfg(test)]
fn select_qualified_physical_mic<'a>(
    qualified: &'a QualifiedDevices,
    _filter: Option<&str>,
) -> Result<&'a AudioDeviceInfo, SonloError> {
    qualified
        .physical_mics
        .first()
        .ok_or_else(|| SonloError::Audio(String::new()))
}

#[cfg(all(test, target_os = "macos"))]
fn cpal_input_name_is_unambiguous(
    _inputs: &[AudioDeviceInfo],
    _selected: &AudioDeviceInfo,
) -> bool {
    true
}

#[cfg(all(test, target_os = "macos"))]
mod vpio {
    use coreaudio_sys::AudioBufferList;

    fn capture_byte_size(_frames: u32, _scratch_frames: usize) -> Option<u32> {
        None
    }

    unsafe fn zero_output_buffers(_io_data: *mut AudioBufferList) {}

    #[cfg(test)]
    mod tests {
        use super::*;
        use coreaudio_sys::AudioBuffer;
        use std::ptr;

        /// [TC-AUD-037] VPIO accepts a full scratch buffer and drops larger frames.
        #[test]
        fn vpio_frame_bounds_allow_scratch_capacity_only() {
            assert_eq!(capture_byte_size(512, 16_384), Some(2_048));
            assert_eq!(capture_byte_size(4_096, 16_384), Some(16_384));
            assert_eq!(capture_byte_size(16_384, 16_384), Some(65_536));
            assert_eq!(capture_byte_size(16_385, 16_384), None);
            assert_eq!(capture_byte_size(u32::MAX, usize::MAX), None);
        }

        /// [TC-AUD-038] Render clears all valid buffers, including the flexible-array tail.
        #[test]
        fn vpio_silence_zeroes_multiple_valid_buffers() {
            #[repr(C)]
            struct BufferList {
                count: u32,
                buffers: [AudioBuffer; 3],
            }
            let mut first = [1u8; 4];
            let mut last = [2u8; 7];
            let mut list = BufferList {
                count: 3,
                buffers: [
                    AudioBuffer {
                        mNumberChannels: 1,
                        mDataByteSize: 4,
                        mData: first.as_mut_ptr().cast(),
                    },
                    AudioBuffer {
                        mNumberChannels: 1,
                        mDataByteSize: 4,
                        mData: ptr::null_mut(),
                    },
                    AudioBuffer {
                        mNumberChannels: 1,
                        mDataByteSize: 5,
                        mData: last.as_mut_ptr().cast(),
                    },
                ],
            };
            assert_eq!(
                std::mem::offset_of!(BufferList, buffers),
                std::mem::offset_of!(AudioBufferList, mBuffers),
            );
            // SAFETY: The list has a compatible C header and three descriptors. Each non-null
            // buffer is writable for at least the byte count in its descriptor.
            unsafe {
                zero_output_buffers(ptr::null_mut());
                zero_output_buffers(ptr::from_mut(&mut list).cast());
            }
            assert_eq!(first, [0; 4]);
            assert_eq!(last, [0, 0, 0, 0, 0, 2, 2]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::qualify_input_devices;
    use crate::manifest::load_device_manifest;

    fn input(uid: &str, name: &str, is_default_input: bool) -> AudioDeviceInfo {
        AudioDeviceInfo {
            uid: uid.to_owned(),
            name: name.to_owned(),
            is_default_input,
            is_aggregate: false,
            sub_device_uids: Vec::new(),
        }
    }

    /// [TC-AUD-039] A default self mic or loopback aggregate blocks implicit capture.
    #[test]
    fn physical_mic_selection_rejects_default_loopback_devices() {
        let manifest = load_device_manifest().expect("valid manifest fixture");
        let physical = input("physical", "Built-in Mic", false);
        let self_mic = input(
            &manifest.main_device_uid,
            &manifest.visible_device_name,
            true,
        );
        let aggregate = AudioDeviceInfo {
            is_aggregate: true,
            sub_device_uids: vec![manifest.main_device_uid.clone()],
            ..input("aggregate", "Loopback Aggregate", true)
        };

        for blocked in [self_mic, aggregate] {
            let qualified = qualify_input_devices(&[blocked, physical.clone()], &manifest);
            assert!(matches!(
                select_qualified_physical_mic(&qualified, None),
                Err(SonloError::Audio(_))
            ));
        }
    }

    /// [TC-AUD-040] Explicit filters resolve against qualified microphones only.
    #[test]
    fn physical_mic_selection_matches_only_qualified_input_names() {
        let manifest = load_device_manifest().expect("valid manifest fixture");
        let self_mic = input(
            &manifest.main_device_uid,
            &manifest.visible_device_name,
            true,
        );
        let first = input("other", "Built-in Mic", false);
        let usb = input("usb", "Studio USB Mic", false);
        let qualified = qualify_input_devices(&[self_mic, first, usb.clone()], &manifest);

        assert_eq!(
            select_qualified_physical_mic(&qualified, Some("uSb mIc")),
            Ok(&usb)
        );
        for filter in ["absent", &manifest.visible_device_name] {
            let Err(SonloError::Audio(message)) =
                select_qualified_physical_mic(&qualified, Some(filter))
            else {
                panic!("filter {filter:?} must reject unqualified inputs");
            };
            assert!(message.contains("Built-in Mic"));
            assert!(message.contains("Studio USB Mic"));
            assert!(!message.contains(&manifest.hidden_writer_name));
        }
    }

    /// [TC-AUD-042] CPAL name lookup fails closed if the HAL UID is ambiguous or missing.
    #[cfg(target_os = "macos")]
    #[test]
    fn cpal_input_binding_rejects_duplicate_or_changed_identity() {
        let selected = input("physical", "Studio USB Mic", false);
        let duplicate = input("loopback", "Studio USB Mic", false);
        assert!(cpal_input_name_is_unambiguous(
            std::slice::from_ref(&selected),
            &selected
        ));
        assert!(!cpal_input_name_is_unambiguous(
            &[selected.clone(), duplicate.clone()],
            &selected,
        ));
        assert!(!cpal_input_name_is_unambiguous(&[duplicate], &selected));
    }

    /// [TC-AUD-041] Implicit capture prefers the qualified default and can use the first mic.
    #[test]
    fn physical_mic_selection_prefers_default_then_first_input() {
        let manifest = load_device_manifest().expect("valid manifest fixture");
        let first = input("first", "Built-in Mic", false);
        let default = input("usb", "Studio USB Mic", true);
        let qualified = qualify_input_devices(&[first.clone(), default.clone()], &manifest);
        assert_eq!(
            select_qualified_physical_mic(&qualified, None),
            Ok(&default)
        );
        let qualified = qualify_input_devices(std::slice::from_ref(&first), &manifest);
        assert_eq!(select_qualified_physical_mic(&qualified, None), Ok(&first));
        let qualified = qualify_input_devices(&[], &manifest);
        assert!(matches!(
            select_qualified_physical_mic(&qualified, None),
            Err(SonloError::Audio(_))
        ));
    }
}
