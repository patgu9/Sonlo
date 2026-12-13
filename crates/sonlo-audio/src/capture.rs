//! Physical microphone capture and AEC backend selection.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use ringbuf::traits::{Producer, Split};
use ringbuf::{HeapCons, HeapRb};
use serde::{Deserialize, Serialize};
use sonlo_core::types::{DeviceManifest, SonloError};

use crate::devices::{
    enumerate_cpal_input_devices, inspect_default_output_device, qualify_input_devices,
    AudioDeviceInfo, OutputRouteKind, QualifiedDevices,
};
use crate::platform::{current_aec_capability, with_cpal_host, PlatformAecCapability};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AecMode {
    #[default]
    Auto,
    On,
    Off,
}

impl AecMode {
    pub fn parse(value: &str) -> Result<Self, SonloError> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "on" | "true" | "1" => Ok(Self::On),
            "off" | "false" | "0" => Ok(Self::Off),
            _ => Err(SonloError::Audio(format!(
                "invalid AEC mode {value:?}. Expected auto, on, or off"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::On => "on",
            Self::Off => "off",
        }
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
    pub fn parse(value: &str) -> Result<Self, SonloError> {
        match value.trim().to_ascii_lowercase().as_str() {
            "default" => Ok(Self::Default),
            "min" => Ok(Self::Min),
            "mid" => Ok(Self::Mid),
            "max" => Ok(Self::Max),
            _ => Err(SonloError::Audio(format!(
                "invalid AEC ducking level {value:?}. Expected default, min, mid, or max"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Min => "min",
            Self::Mid => "mid",
            Self::Max => "max",
        }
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
            agc_enabled: true,
            advanced_ducking: true,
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
        match self {
            Self::VoiceProcessingIo => "voice_processing_io",
            Self::Cpal => "cpal",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturePlan {
    pub backend: CaptureBackendKind,
    pub allow_fallback_to_cpal: bool,
    pub reason: String,
}

/// Resolves the initial backend and whether it can fall back to CPAL for a platform AEC capability.
pub fn resolve_capture_plan_for_capability(
    aec: &AecConfig,
    output_route: OutputRouteKind,
    capability: PlatformAecCapability,
) -> Result<CapturePlan, SonloError> {
    use CaptureBackendKind::{Cpal, VoiceProcessingIo};

    let (backend, allow_fallback_to_cpal, reason) = match (aec.mode, capability) {
        (AecMode::Off, _) => (Cpal, false, "AEC is disabled".into()),
        (AecMode::On, PlatformAecCapability::MacOsVoiceProcessingIo) => {
            (VoiceProcessingIo, false, "AEC is required".into())
        }
        (AecMode::On, PlatformAecCapability::WindowsWasapiAec) => {
            return Err(SonloError::Audio(
                "Windows WASAPI AEC backend is not yet implemented".into(),
            ));
        }
        (AecMode::On, PlatformAecCapability::None) => {
            return Err(SonloError::Audio(
                "AEC mode on requires macOS VoiceProcessingIO".into(),
            ));
        }
        (AecMode::Auto, PlatformAecCapability::MacOsVoiceProcessingIo)
            if output_route.is_speaker_output() =>
        {
            (
                VoiceProcessingIo,
                true,
                format!("AEC enabled for {} output", output_route.as_str()),
            )
        }
        (AecMode::Auto, PlatformAecCapability::MacOsVoiceProcessingIo) => (
            Cpal,
            false,
            format!("AEC bypassed for {} output", output_route.as_str()),
        ),
        (AecMode::Auto, PlatformAecCapability::WindowsWasapiAec) => (
            Cpal,
            false,
            "Windows WASAPI AEC backend is not yet implemented".into(),
        ),
        (AecMode::Auto, PlatformAecCapability::None) => {
            (Cpal, false, "VoiceProcessingIO requires macOS".into())
        }
    };
    Ok(CapturePlan {
        backend,
        allow_fallback_to_cpal,
        reason,
    })
}

/// Resolves the initial backend and whether it can fall back to CPAL.
pub fn resolve_capture_plan(
    aec: &AecConfig,
    output_route: OutputRouteKind,
    is_macos: bool,
) -> Result<CapturePlan, SonloError> {
    let capability = if is_macos {
        PlatformAecCapability::MacOsVoiceProcessingIo
    } else {
        PlatformAecCapability::None
    };
    resolve_capture_plan_for_capability(aec, output_route, capability)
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

/// Flags device names and capture rates that can indicate Bluetooth hands-free mode.
pub fn is_bluetooth_mic_hint(device_name: &str, sample_rate: u32) -> bool {
    if sample_rate <= 24_000 {
        return true;
    }
    let name = device_name.to_ascii_lowercase();
    ["airpods", "bluetooth", "hands-free"]
        .iter()
        .any(|hint| name.contains(hint))
}

/// Strategy for selecting a qualified physical microphone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MicSelector {
    ExactName(String),
    NameContains(String),
}

fn select_qualified_physical_mic<'a>(
    qualified: &'a QualifiedDevices,
    selector: Option<&MicSelector>,
) -> Result<&'a AudioDeviceInfo, SonloError> {
    match selector {
        Some(MicSelector::ExactName(name)) => {
            let mut matches = qualified
                .physical_mics
                .iter()
                .filter(|mic| mic.name == *name);
            let Some(selected) = matches.next() else {
                let available: Vec<&str> = qualified
                    .physical_mics
                    .iter()
                    .map(|mic| mic.name.as_str())
                    .collect();
                return Err(SonloError::Audio(format!(
                    "no qualified physical input matches {name:?}. Available: {available:?}"
                )));
            };
            if matches.next().is_some() {
                return Err(SonloError::Audio(format!(
                    "qualified physical input name {name:?} is ambiguous"
                )));
            }
            Ok(selected)
        }
        Some(MicSelector::NameContains(filter)) => {
            let needle = filter.to_lowercase();
            qualified
                .physical_mics
                .iter()
                .find(|mic| mic.name.to_lowercase().contains(&needle))
                .ok_or_else(|| {
                    let available: Vec<&str> = qualified
                        .physical_mics
                        .iter()
                        .map(|mic| mic.name.as_str())
                        .collect();
                    SonloError::Audio(format!(
                        "no qualified physical input matches --input-device {filter:?}. Available: {available:?}"
                    ))
                })
        }
        None => {
            if let Some(error) = &qualified.default_input_error {
                return Err(SonloError::Audio(format!(
                    "default input failed anti-loopback qualification ({error:?}). Select a physical input with --input-device"
                )));
            }
            qualified
                .physical_mics
                .iter()
                .find(|mic| mic.is_default_input)
                .or_else(|| qualified.physical_mics.first())
                .ok_or_else(|| SonloError::Audio("no qualified physical input available".into()))
        }
    }
}

#[derive(Default)]
pub(crate) struct CaptureState {
    pub(crate) active: AtomicBool,
    pub(crate) input_callbacks: AtomicU64,
    pub(crate) dropped_frames: AtomicU64,
    pub(crate) render_errors: AtomicU64,
}

impl CaptureState {
    pub(crate) fn record_dropped_frames(&self, frames: usize) {
        if frames != 0 {
            self.dropped_frames
                .fetch_add(frames as u64, Ordering::Relaxed);
        }
    }
}

pub(crate) enum CaptureBackend {
    Cpal {
        _stream: cpal::Stream,
    },
    #[cfg(target_os = "macos")]
    VoiceProcessingIo {
        _unit: crate::platform::macos::vpio::VoiceProcessingIo,
    },
}

pub(crate) struct StartedCapture {
    pub(crate) backend: CaptureBackend,
    pub(crate) state: Arc<CaptureState>,
    pub(crate) sample_rate: u32,
    pub(crate) ducking_configured: bool,
}

/// Owns the selected physical microphone stream and releases it on drop.
pub struct PhysicalMicCapture {
    _backend: CaptureBackend,
    state: Arc<CaptureState>,
    telemetry: CaptureTelemetry,
}

impl PhysicalMicCapture {
    /// Starts capture with the sample gate closed. The consumer receives mono f32 frames.
    pub fn start(
        device_filter: Option<&str>,
        manifest: &DeviceManifest,
        aec: AecConfig,
    ) -> Result<(Self, HeapCons<f32>), SonloError> {
        let selector = device_filter.map(|filter| MicSelector::NameContains(filter.to_owned()));
        Self::start_with_selector(selector.as_ref(), manifest, aec)
    }

    /// Starts capture using a typed microphone selector with the sample gate closed.
    pub fn start_with_selector(
        selector: Option<&MicSelector>,
        manifest: &DeviceManifest,
        aec: AecConfig,
    ) -> Result<(Self, HeapCons<f32>), SonloError> {
        let inputs = enumerate_cpal_input_devices();
        let qualified = qualify_input_devices(&inputs, manifest);
        let selected = select_qualified_physical_mic(&qualified, selector)?;
        let output = inspect_default_output_device();
        let output_route = output
            .as_ref()
            .map_or(OutputRouteKind::Unknown, |d| d.route_kind);
        let plan =
            resolve_capture_plan_for_capability(&aec, output_route, current_aec_capability())?;

        let (started, consumer, fallback_reason) = match plan.backend {
            CaptureBackendKind::Cpal => {
                let (started, consumer) = start_cpal(selected)?;
                (started, consumer, None)
            }
            CaptureBackendKind::VoiceProcessingIo => match start_voice_processing(selected, aec) {
                Ok((started, consumer)) => (started, consumer, None),
                Err(error) if plan.allow_fallback_to_cpal => {
                    tracing::warn!(%error, "VoiceProcessingIO capture failed. Falling back to CPAL");
                    let (started, consumer) = start_cpal(selected)?;
                    (started, consumer, Some(error.to_string()))
                }
                Err(error) => return Err(error),
            },
        };
        let StartedCapture {
            backend,
            state,
            sample_rate,
            ducking_configured,
        } = started;
        let active_backend = match backend {
            CaptureBackend::Cpal { .. } => CaptureBackendKind::Cpal,
            #[cfg(target_os = "macos")]
            CaptureBackend::VoiceProcessingIo { .. } => CaptureBackendKind::VoiceProcessingIo,
        };
        let aec_enabled = active_backend == CaptureBackendKind::VoiceProcessingIo;
        Ok((
            Self {
                _backend: backend,
                state,
                telemetry: CaptureTelemetry {
                    requested_mode: aec.mode,
                    active_backend,
                    device_name: selected.name.clone(),
                    device_uid: selected.uid.clone(),
                    sample_rate,
                    aec_enabled,
                    agc_enabled: aec_enabled && aec.agc_enabled,
                    ducking_configured,
                    advanced_ducking: ducking_configured && aec.advanced_ducking,
                    ducking_level: aec.ducking_level,
                    output_device_name: output.map(|d| d.name),
                    output_route,
                    plan_reason: plan.reason,
                    fallback_reason,
                    bluetooth_mic_warning: is_bluetooth_mic_hint(&selected.name, sample_rate),
                },
            },
            consumer,
        ))
    }

    /// Opens or closes the gate for publishing captured samples.
    pub fn set_capture_active(&self, active: bool) {
        self.state.active.store(active, Ordering::Release);
    }

    pub fn telemetry(&self) -> &CaptureTelemetry {
        &self.telemetry
    }

    pub fn sample_rate(&self) -> u32 {
        self.telemetry.sample_rate
    }

    pub fn is_aec_active(&self) -> bool {
        self.telemetry.aec_enabled
    }

    pub fn stats(&self) -> CaptureRuntimeStats {
        CaptureRuntimeStats {
            input_callbacks: self.state.input_callbacks.load(Ordering::Relaxed),
            dropped_frames: self.state.dropped_frames.load(Ordering::Relaxed),
            render_errors: self.state.render_errors.load(Ordering::Relaxed),
        }
    }
}

#[cfg(target_os = "macos")]
fn start_voice_processing(
    selected: &AudioDeviceInfo,
    aec: AecConfig,
) -> Result<(StartedCapture, HeapCons<f32>), SonloError> {
    crate::platform::macos::vpio::VoiceProcessingIo::start(selected, aec)
}

#[cfg(not(target_os = "macos"))]
fn start_voice_processing(
    _selected: &AudioDeviceInfo,
    _aec: AecConfig,
) -> Result<(StartedCapture, HeapCons<f32>), SonloError> {
    Err(SonloError::Audio("VoiceProcessingIO requires macOS".into()))
}

fn find_cpal_input_device(selected_name: &str) -> Result<cpal::Device, SonloError> {
    let selected_name = selected_name.to_owned();
    with_cpal_host(move |host| {
        let mut devices = host
            .input_devices()
            .map_err(|e| SonloError::Audio(format!("cannot enumerate CPAL inputs: {e}")))?
            .filter(|device| device.name().is_ok_and(|name| name == selected_name));
        let device = devices.next().ok_or_else(|| {
            SonloError::Audio(format!(
                "qualified input {selected_name:?} is unavailable in CPAL"
            ))
        })?;
        if devices.next().is_some() {
            return Err(SonloError::Audio(format!(
                "CPAL input name {selected_name:?} is ambiguous"
            )));
        }
        Ok(device)
    })?
}

fn start_cpal(selected: &AudioDeviceInfo) -> Result<(StartedCapture, HeapCons<f32>), SonloError> {
    let device = find_cpal_input_device(&selected.name)?;
    // CPAL 0.15 does not expose macOS device IDs. Check the live HAL identity before opening
    // the name match, including inputs excluded during qualification.
    #[cfg(target_os = "macos")]
    if !cpal_input_name_is_unambiguous(&enumerate_cpal_input_devices(), selected) {
        return Err(SonloError::Audio(format!(
            "cannot identify CPAL input {:?} by its CoreAudio UID",
            selected.name
        )));
    }

    let config = device.default_input_config().map_err(|e| {
        SonloError::Audio(format!("cannot configure input {:?}: {e}", selected.name))
    })?;
    let sample_rate = config.sample_rate().0;
    if sample_rate == 0 || config.channels() == 0 {
        return Err(SonloError::Audio(format!(
            "invalid CPAL capture format for {:?}",
            selected.name
        )));
    }

    let state = Arc::new(CaptureState::default());
    let (producer, consumer) = capture_ring(sample_rate).split();
    let sample_format = config.sample_format();
    let config = config.config();
    let stream = match sample_format {
        SampleFormat::F32 => build_cpal_stream::<f32>(&device, &config, producer, &state),
        SampleFormat::F64 => build_cpal_stream::<f64>(&device, &config, producer, &state),
        SampleFormat::I8 => build_cpal_stream::<i8>(&device, &config, producer, &state),
        SampleFormat::I16 => build_cpal_stream::<i16>(&device, &config, producer, &state),
        SampleFormat::I32 => build_cpal_stream::<i32>(&device, &config, producer, &state),
        SampleFormat::I64 => build_cpal_stream::<i64>(&device, &config, producer, &state),
        SampleFormat::U8 => build_cpal_stream::<u8>(&device, &config, producer, &state),
        SampleFormat::U16 => build_cpal_stream::<u16>(&device, &config, producer, &state),
        SampleFormat::U32 => build_cpal_stream::<u32>(&device, &config, producer, &state),
        SampleFormat::U64 => build_cpal_stream::<u64>(&device, &config, producer, &state),
        other => {
            return Err(SonloError::Audio(format!(
                "unsupported CPAL input sample format: {other}"
            )))
        }
    }
    .map_err(|e| SonloError::Audio(format!("cannot open CPAL input {:?}: {e}", selected.name)))?;
    stream.play().map_err(|e| {
        SonloError::Audio(format!("cannot start CPAL input {:?}: {e}", selected.name))
    })?;
    Ok((
        StartedCapture {
            backend: CaptureBackend::Cpal { _stream: stream },
            state,
            sample_rate,
            ducking_configured: false,
        },
        consumer,
    ))
}

fn build_cpal_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut producer: ringbuf::HeapProd<f32>,
    state: &Arc<CaptureState>,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let callback_state = Arc::clone(state);
    let error_state = Arc::clone(state);
    device.build_input_stream(
        config,
        move |samples: &[T], _| {
            callback_state
                .input_callbacks
                .fetch_add(1, Ordering::Relaxed);
            if callback_state.active.load(Ordering::Acquire) {
                let frames = samples.chunks_exact(channels);
                let count = frames.len();
                let pushed = producer.push_iter(frames.map(|frame| frame[0].to_sample::<f32>()));
                callback_state.record_dropped_frames(count - pushed);
            }
        },
        move |_error| {
            error_state.render_errors.fetch_add(1, Ordering::Relaxed);
        },
        None,
    )
}

pub(crate) fn capture_ring(sample_rate: u32) -> HeapRb<f32> {
    HeapRb::new(sample_rate as usize * 4)
}

#[cfg(target_os = "macos")]
fn cpal_input_name_is_unambiguous(inputs: &[AudioDeviceInfo], selected: &AudioDeviceInfo) -> bool {
    let mut matches = inputs.iter().filter(|input| input.name == selected.name);
    matches
        .next()
        .is_some_and(|input| input.uid == selected.uid)
        && matches.next().is_none()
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
            select_qualified_physical_mic(
                &qualified,
                Some(&MicSelector::NameContains("uSb mIc".into())),
            ),
            Ok(&usb)
        );
        for filter in ["absent", &manifest.visible_device_name] {
            let Err(SonloError::Audio(message)) = select_qualified_physical_mic(
                &qualified,
                Some(&MicSelector::NameContains(filter.to_owned())),
            ) else {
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

    /// [TC-AUD-063] Exact selection matches only the exact qualified mic and never falls back when offline.
    #[test]
    fn physical_mic_exact_selection_rejects_prefix_and_offline_fallback() {
        let manifest = load_device_manifest().expect("valid manifest fixture");
        let self_mic = input(
            &manifest.main_device_uid,
            &manifest.visible_device_name,
            false,
        );
        let usb_pro = input("usb-pro", "USB Mic Pro", true);
        let usb = input("usb", "USB Mic", false);

        let qualified =
            qualify_input_devices(&[self_mic.clone(), usb_pro.clone(), usb.clone()], &manifest);
        assert_eq!(
            select_qualified_physical_mic(
                &qualified,
                Some(&MicSelector::ExactName("USB Mic".into()))
            ),
            Ok(&usb)
        );
        assert!(matches!(
            select_qualified_physical_mic(
                &qualified,
                Some(&MicSelector::ExactName("usb mic".into()))
            ),
            Err(SonloError::Audio(_))
        ));

        let offline = qualify_input_devices(&[self_mic, usb_pro], &manifest);
        let Err(SonloError::Audio(message)) = select_qualified_physical_mic(
            &offline,
            Some(&MicSelector::ExactName("USB Mic".into())),
        ) else {
            panic!("offline exact mic must fail instead of selecting a prefix match or default");
        };
        assert!(message.contains("USB Mic Pro"));
        assert!(!message.contains(&manifest.hidden_writer_name));

        assert!(matches!(
            select_qualified_physical_mic(
                &offline,
                Some(&MicSelector::ExactName(manifest.visible_device_name)),
            ),
            Err(SonloError::Audio(_))
        ));
    }

    /// [TC-AUD-064] Exact selection rejects duplicate qualified names instead of picking arbitrarily.
    #[test]
    fn physical_mic_exact_selection_rejects_duplicate_qualified_names() {
        let manifest = load_device_manifest().expect("valid manifest fixture");
        let first = input("usb-1", "USB Mic", true);
        let second = input("usb-2", "USB Mic", false);
        let builtin = input("builtin", "Built-in Mic", false);

        let duplicate = qualify_input_devices(&[first.clone(), second, builtin.clone()], &manifest);
        assert!(matches!(
            select_qualified_physical_mic(
                &duplicate,
                Some(&MicSelector::ExactName("USB Mic".into()))
            ),
            Err(SonloError::Audio(_))
        ));
        assert_eq!(
            select_qualified_physical_mic(
                &duplicate,
                Some(&MicSelector::ExactName("Built-in Mic".into())),
            ),
            Ok(&builtin)
        );

        let unique = qualify_input_devices(&[first.clone(), builtin], &manifest);
        assert_eq!(
            select_qualified_physical_mic(&unique, Some(&MicSelector::ExactName("USB Mic".into()))),
            Ok(&first)
        );
    }

    /// [TC-AUD-065] Partial CLI selection preserves case-insensitive substring matching.
    #[test]
    fn physical_mic_partial_selection_preserves_substring_matching() {
        let manifest = load_device_manifest().expect("valid manifest fixture");
        let usb_pro = input("usb-pro", "USB Mic Pro", false);
        let usb = input("usb", "USB Mic", false);

        let qualified = qualify_input_devices(&[usb_pro.clone(), usb], &manifest);
        assert_eq!(
            select_qualified_physical_mic(
                &qualified,
                Some(&MicSelector::NameContains("usb mic".into())),
            ),
            Ok(&usb_pro)
        );

        let offline = qualify_input_devices(std::slice::from_ref(&usb_pro), &manifest);
        assert_eq!(
            select_qualified_physical_mic(
                &offline,
                Some(&MicSelector::NameContains("usb mic".into())),
            ),
            Ok(&usb_pro)
        );
    }

    /// [TC-AUD-058] VPIO capture gate keeps `MuteOutput` disabled across startup and transitions.
    #[cfg(target_os = "macos")]
    #[test]
    fn vpio_capture_gate_keeps_mute_output_disabled_across_transitions() {
        let unit = crate::platform::macos::vpio::VoiceProcessingIo::new()
            .expect("VoiceProcessingIO component should instantiate");
        let aec = AecConfig::default();
        let ducking_configured = unit
            .configure_voice_processing(aec)
            .expect("VPIO voice processing configuration should succeed");
        let state = Arc::new(CaptureState::default());
        let capture = PhysicalMicCapture {
            _backend: CaptureBackend::VoiceProcessingIo { _unit: unit },
            state,
            telemetry: CaptureTelemetry {
                requested_mode: aec.mode,
                active_backend: CaptureBackendKind::VoiceProcessingIo,
                device_name: "Test Mic".into(),
                device_uid: "test-mic".into(),
                sample_rate: 48_000,
                aec_enabled: true,
                agc_enabled: aec.agc_enabled,
                ducking_configured,
                advanced_ducking: ducking_configured && aec.advanced_ducking,
                ducking_level: aec.ducking_level,
                output_device_name: None,
                output_route: OutputRouteKind::BuiltInSpeaker,
                plan_reason: "test".into(),
                fallback_reason: None,
                bluetooth_mic_warning: false,
            },
        };
        let mute_output = |capture: &PhysicalMicCapture| {
            let PhysicalMicCapture {
                _backend: backend, ..
            } = capture;
            match backend {
                CaptureBackend::VoiceProcessingIo { _unit: unit } => unit.mute_output_property(),
                CaptureBackend::Cpal { .. } => unreachable!("expected VoiceProcessingIo backend"),
            }
        };

        assert!(
            !capture.state.active.load(Ordering::Acquire),
            "capture gate must start closed after VPIO configuration"
        );
        assert_eq!(
            mute_output(&capture),
            Ok(0),
            "VPIO MuteOutput must remain 0 after configure_voice_processing to avoid process-wide CoreAudio input mute"
        );

        capture.set_capture_active(true);
        assert!(capture.state.active.load(Ordering::Acquire));
        assert_eq!(
            mute_output(&capture),
            Ok(0),
            "VPIO MuteOutput must remain 0 when capture gate opens"
        );

        capture.set_capture_active(false);
        assert!(!capture.state.active.load(Ordering::Acquire));
        assert_eq!(
            mute_output(&capture),
            Ok(0),
            "VPIO MuteOutput must remain 0 when capture gate closes"
        );
    }
}
