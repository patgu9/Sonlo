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
use crate::platform::PlatformAecCapability;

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
    _aec: &AecConfig,
    _output_route: OutputRouteKind,
    _capability: PlatformAecCapability,
) -> Result<CapturePlan, SonloError> {
    Err(SonloError::Audio("unimplemented".into()))
}

/// Resolves the initial backend and whether it can fall back to CPAL.
pub fn resolve_capture_plan(
    aec: &AecConfig,
    output_route: OutputRouteKind,
    is_macos: bool,
) -> Result<CapturePlan, SonloError> {
    use CaptureBackendKind::{Cpal, VoiceProcessingIo};

    let (backend, allow_fallback_to_cpal, reason) = match aec.mode {
        AecMode::Off => (Cpal, false, "AEC is disabled".into()),
        AecMode::On if is_macos => (VoiceProcessingIo, false, "AEC is required".into()),
        AecMode::On => {
            return Err(SonloError::Audio(
                "AEC mode on requires macOS VoiceProcessingIO".into(),
            ));
        }
        AecMode::Auto if !is_macos => (Cpal, false, "VoiceProcessingIO requires macOS".into()),
        AecMode::Auto if output_route.is_speaker_output() => (
            VoiceProcessingIo,
            true,
            format!("AEC enabled for {} output", output_route.as_str()),
        ),
        AecMode::Auto => (
            Cpal,
            false,
            format!("AEC bypassed for {} output", output_route.as_str()),
        ),
    };
    Ok(CapturePlan {
        backend,
        allow_fallback_to_cpal,
        reason,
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

fn select_qualified_physical_mic<'a>(
    qualified: &'a QualifiedDevices,
    filter: Option<&str>,
) -> Result<&'a AudioDeviceInfo, SonloError> {
    if let Some(filter) = filter {
        let needle = filter.to_lowercase();
        return qualified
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
            });
    }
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

#[derive(Default)]
struct CaptureState {
    active: AtomicBool,
    input_callbacks: AtomicU64,
    dropped_frames: AtomicU64,
    render_errors: AtomicU64,
}

impl CaptureState {
    fn record_dropped_frames(&self, frames: usize) {
        if frames != 0 {
            self.dropped_frames
                .fetch_add(frames as u64, Ordering::Relaxed);
        }
    }
}

enum CaptureBackend {
    Cpal {
        _stream: cpal::Stream,
    },
    #[cfg(target_os = "macos")]
    VoiceProcessingIo(vpio::VoiceProcessingIo),
}

struct StartedCapture {
    backend: CaptureBackend,
    state: Arc<CaptureState>,
    sample_rate: u32,
    ducking_configured: bool,
}

/// Owns the selected physical microphone stream and releases it on drop.
pub struct PhysicalMicCapture {
    backend: CaptureBackend,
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
        let inputs = enumerate_cpal_input_devices();
        let qualified = qualify_input_devices(&inputs, manifest);
        let selected = select_qualified_physical_mic(&qualified, device_filter)?;
        let output = inspect_default_output_device();
        let output_route = output
            .as_ref()
            .map_or(OutputRouteKind::Unknown, |d| d.route_kind);
        let plan = resolve_capture_plan(&aec, output_route, cfg!(target_os = "macos"))?;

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
            CaptureBackend::VoiceProcessingIo(_) => CaptureBackendKind::VoiceProcessingIo,
        };
        let aec_enabled = active_backend == CaptureBackendKind::VoiceProcessingIo;
        Ok((
            Self {
                backend,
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
        match &self.backend {
            CaptureBackend::Cpal { .. } => self.state.active.store(active, Ordering::Release),
            #[cfg(target_os = "macos")]
            CaptureBackend::VoiceProcessingIo(unit) => {
                if !active {
                    self.state.active.store(false, Ordering::Release);
                }
                unit.set_muted(!active);
                if active {
                    self.state.active.store(true, Ordering::Release);
                }
            }
        }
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
    vpio::VoiceProcessingIo::start(selected, aec)
}

#[cfg(not(target_os = "macos"))]
fn start_voice_processing(
    _selected: &AudioDeviceInfo,
    _aec: AecConfig,
) -> Result<(StartedCapture, HeapCons<f32>), SonloError> {
    Err(SonloError::Audio("VoiceProcessingIO requires macOS".into()))
}

fn start_cpal(selected: &AudioDeviceInfo) -> Result<(StartedCapture, HeapCons<f32>), SonloError> {
    let host = cpal::default_host();
    let mut devices = host
        .input_devices()
        .map_err(|e| SonloError::Audio(format!("cannot enumerate CPAL inputs: {e}")))?
        .filter(|device| device.name().is_ok_and(|name| name == selected.name));
    let device = devices.next().ok_or_else(|| {
        SonloError::Audio(format!(
            "qualified input {:?} is unavailable in CPAL",
            selected.name
        ))
    })?;
    if devices.next().is_some() {
        return Err(SonloError::Audio(format!(
            "CPAL input name {:?} is ambiguous",
            selected.name
        )));
    }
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

fn capture_ring(sample_rate: u32) -> HeapRb<f32> {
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

#[cfg(target_os = "macos")]
mod vpio {
    use std::ffi::c_void;
    use std::ptr;

    use coreaudio_sys::{
        kAUVoiceIOOtherAudioDuckingLevelDefault, kAUVoiceIOOtherAudioDuckingLevelMax,
        kAUVoiceIOOtherAudioDuckingLevelMid, kAUVoiceIOOtherAudioDuckingLevelMin,
        kAUVoiceIOProperty_BypassVoiceProcessing, kAUVoiceIOProperty_MuteOutput,
        kAUVoiceIOProperty_OtherAudioDuckingConfiguration,
        kAUVoiceIOProperty_VoiceProcessingEnableAGC, kAudioFormatFlagIsFloat,
        kAudioFormatFlagIsPacked, kAudioFormatLinearPCM, kAudioOutputUnitProperty_CurrentDevice,
        kAudioOutputUnitProperty_EnableIO, kAudioOutputUnitProperty_SetInputCallback,
        kAudioUnitManufacturer_Apple, kAudioUnitProperty_MaximumFramesPerSlice,
        kAudioUnitProperty_SetRenderCallback, kAudioUnitProperty_StreamFormat,
        kAudioUnitRenderAction_OutputIsSilence, kAudioUnitScope_Global, kAudioUnitScope_Input,
        kAudioUnitScope_Output, kAudioUnitSubType_VoiceProcessingIO, kAudioUnitType_Output,
        AURenderCallbackStruct, AUVoiceIOOtherAudioDuckingConfiguration, AudioBuffer,
        AudioBufferList, AudioComponentDescription, AudioComponentFindNext,
        AudioComponentInstanceDispose, AudioComponentInstanceNew, AudioOutputUnitStart,
        AudioOutputUnitStop, AudioStreamBasicDescription, AudioTimeStamp, AudioUnit,
        AudioUnitGetProperty, AudioUnitInitialize, AudioUnitRender, AudioUnitRenderActionFlags,
        AudioUnitSetProperty, AudioUnitUninitialize, OSStatus,
    };

    use super::{
        capture_ring, AecConfig, AecDuckingLevel, Arc, AudioDeviceInfo, CaptureBackend,
        CaptureState, HeapCons, Ordering, Producer, SonloError, Split, StartedCapture,
    };
    use crate::devices::{get_device_nominal_sample_rate, translate_uid_to_audio_device_id};

    const OUTPUT_BUS: u32 = 0;
    const INPUT_BUS: u32 = 1;
    const MIN_SCRATCH_FRAMES: u32 = 16_384;
    const BYTES_PER_FRAME: u32 = std::mem::size_of::<f32>() as u32;

    struct VpioCallbackCtx {
        unit: AudioUnit,
        state: Arc<CaptureState>,
        producer: ringbuf::HeapProd<f32>,
        scratch: Vec<f32>,
    }

    pub(super) struct VoiceProcessingIo {
        unit: AudioUnit,
        ctx_ptr: *mut VpioCallbackCtx,
    }

    impl VoiceProcessingIo {
        fn new() -> Result<Self, SonloError> {
            let description = AudioComponentDescription {
                componentType: kAudioUnitType_Output,
                componentSubType: kAudioUnitSubType_VoiceProcessingIO,
                componentManufacturer: kAudioUnitManufacturer_Apple,
                componentFlags: 0,
                componentFlagsMask: 0,
            };
            // SAFETY: The component description is initialized and borrowed only for the call.
            let component =
                unsafe { AudioComponentFindNext(ptr::null_mut(), ptr::from_ref(&description)) };
            if component.is_null() {
                return Err(SonloError::Audio(
                    "macOS VoiceProcessingIO component is unavailable".into(),
                ));
            }
            let mut unit = ptr::null_mut();
            // SAFETY: The component came from AudioComponentFindNext and the output pointer is valid.
            let status = unsafe { AudioComponentInstanceNew(component, ptr::from_mut(&mut unit)) };
            if unit.is_null() {
                check_status("create instance", status)?;
                return Err(SonloError::Audio(
                    "VoiceProcessingIO returned a null instance".into(),
                ));
            }
            let owned = Self {
                unit,
                ctx_ptr: ptr::null_mut(),
            };
            check_status("create instance", status)?;
            Ok(owned)
        }

        pub(super) fn start(
            selected: &AudioDeviceInfo,
            aec: AecConfig,
        ) -> Result<(StartedCapture, HeapCons<f32>), SonloError> {
            let device_id = translate_uid_to_audio_device_id(&selected.uid).ok_or_else(|| {
                SonloError::Audio(format!(
                    "cannot resolve CoreAudio input UID {:?}",
                    selected.uid
                ))
            })?;
            let sample_rate = get_device_nominal_sample_rate(device_id).unwrap_or(48_000);
            let mut capture = Self::new()?;

            // VoiceProcessingIO needs both buses for its echo reference. Only the input bus
            // is bound to the qualified microphone. The output follows the system default.
            capture.set_property(
                kAudioOutputUnitProperty_EnableIO,
                kAudioUnitScope_Input,
                INPUT_BUS,
                &1u32,
                "enable input bus",
            )?;
            capture.set_property(
                kAudioOutputUnitProperty_EnableIO,
                kAudioUnitScope_Output,
                OUTPUT_BUS,
                &1u32,
                "enable output bus",
            )?;
            capture.set_property(
                kAudioOutputUnitProperty_CurrentDevice,
                kAudioUnitScope_Input,
                INPUT_BUS,
                &device_id,
                "bind physical microphone",
            )?;

            let format = AudioStreamBasicDescription {
                mSampleRate: f64::from(sample_rate),
                mFormatID: kAudioFormatLinearPCM,
                mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
                mBytesPerPacket: BYTES_PER_FRAME,
                mFramesPerPacket: 1,
                mBytesPerFrame: BYTES_PER_FRAME,
                mChannelsPerFrame: 1,
                mBitsPerChannel: 32,
                mReserved: 0,
            };
            capture.set_property(
                kAudioUnitProperty_StreamFormat,
                kAudioUnitScope_Output,
                INPUT_BUS,
                &format,
                "set input capture format",
            )?;
            capture.set_property(
                kAudioUnitProperty_StreamFormat,
                kAudioUnitScope_Input,
                OUTPUT_BUS,
                &format,
                "set output render format",
            )?;

            capture.set_global(
                kAUVoiceIOProperty_BypassVoiceProcessing,
                &0u32,
                "enable voice processing",
            )?;
            capture.set_global(
                kAUVoiceIOProperty_VoiceProcessingEnableAGC,
                &u32::from(aec.agc_enabled),
                "configure AGC",
            )?;
            let ducking_configured = capture.configure_ducking(aec);
            capture.set_global(
                kAUVoiceIOProperty_MuteOutput,
                &1u32,
                "mute idle voice processing",
            )?;

            let max_frames = capture.maximum_frames_per_slice()?.max(MIN_SCRATCH_FRAMES);
            let state = Arc::new(CaptureState::default());
            let (producer, consumer) = capture_ring(sample_rate).split();
            capture.ctx_ptr = Box::into_raw(Box::new(VpioCallbackCtx {
                unit: capture.unit,
                state: Arc::clone(&state),
                producer,
                scratch: vec![0.0; max_frames as usize],
            }));
            let input_callback = AURenderCallbackStruct {
                inputProc: Some(vpio_input_callback),
                inputProcRefCon: capture.ctx_ptr.cast(),
            };
            capture.set_global(
                kAudioOutputUnitProperty_SetInputCallback,
                &input_callback,
                "register input callback",
            )?;
            let output_callback = AURenderCallbackStruct {
                inputProc: Some(vpio_silent_render_callback),
                inputProcRefCon: ptr::null_mut(),
            };
            capture.set_property(
                kAudioUnitProperty_SetRenderCallback,
                kAudioUnitScope_Input,
                OUTPUT_BUS,
                &output_callback,
                "register silent render callback",
            )?;

            // SAFETY: The live instance has its formats and callbacks configured, and the input
            // callback context has a stable heap address owned by capture until teardown.
            let status = unsafe { AudioUnitInitialize(capture.unit) };
            check_status("initialize", status)?;
            // SAFETY: Initialization succeeded and the callback context remains valid.
            let status = unsafe { AudioOutputUnitStart(capture.unit) };
            check_status("start", status)?;

            Ok((
                StartedCapture {
                    backend: CaptureBackend::VoiceProcessingIo(capture),
                    state,
                    sample_rate,
                    ducking_configured,
                },
                consumer,
            ))
        }

        fn set_property<T>(
            &self,
            property: u32,
            scope: u32,
            bus: u32,
            value: &T,
            operation: &str,
        ) -> Result<(), SonloError> {
            // SAFETY: The instance is live. Each caller supplies the CoreAudio value type for
            // the property, scope, and bus, and AudioUnitSetProperty copies the bytes.
            let status = unsafe {
                AudioUnitSetProperty(
                    self.unit,
                    property,
                    scope,
                    bus,
                    ptr::from_ref(value).cast(),
                    std::mem::size_of::<T>() as u32,
                )
            };
            check_status(operation, status)
        }

        fn set_global<T>(
            &self,
            property: u32,
            value: &T,
            operation: &str,
        ) -> Result<(), SonloError> {
            self.set_property(
                property,
                kAudioUnitScope_Global,
                OUTPUT_BUS,
                value,
                operation,
            )
        }

        fn configure_ducking(&self, aec: AecConfig) -> bool {
            let config = AUVoiceIOOtherAudioDuckingConfiguration {
                mEnableAdvancedDucking: u8::from(aec.advanced_ducking),
                mDuckingLevel: match aec.ducking_level {
                    AecDuckingLevel::Default => kAUVoiceIOOtherAudioDuckingLevelDefault,
                    AecDuckingLevel::Min => kAUVoiceIOOtherAudioDuckingLevelMin,
                    AecDuckingLevel::Mid => kAUVoiceIOOtherAudioDuckingLevelMid,
                    AecDuckingLevel::Max => kAUVoiceIOOtherAudioDuckingLevelMax,
                },
            };
            if let Err(error) = self.set_global(
                kAUVoiceIOProperty_OtherAudioDuckingConfiguration,
                &config,
                "configure other audio ducking",
            ) {
                tracing::warn!(%error, "VoiceProcessingIO other audio ducking is unavailable");
                return false;
            }
            true
        }

        fn maximum_frames_per_slice(&self) -> Result<u32, SonloError> {
            let mut frames = 0u32;
            let mut size = std::mem::size_of::<u32>() as u32;
            // SAFETY: The unit is live, and frames and size point to writable UInt32 storage.
            let status = unsafe {
                AudioUnitGetProperty(
                    self.unit,
                    kAudioUnitProperty_MaximumFramesPerSlice,
                    kAudioUnitScope_Global,
                    OUTPUT_BUS,
                    ptr::from_mut(&mut frames).cast(),
                    ptr::from_mut(&mut size),
                )
            };
            check_status("query maximum frames per slice", status)?;
            Ok(frames)
        }

        pub(super) fn set_muted(&self, muted: bool) {
            if let Err(error) = self.set_global(
                kAUVoiceIOProperty_MuteOutput,
                &u32::from(muted),
                "change voice processing mute",
            ) {
                tracing::warn!(%error, muted, "VoiceProcessingIO mute change failed");
            }
        }
    }

    impl Drop for VoiceProcessingIo {
        fn drop(&mut self) {
            // SAFETY: We own the live instance and preserve the supplied callback context through
            // stop, uninitialize, and disposal, including when setup failed before start.
            let (stopped, uninitialized, disposed) = unsafe {
                (
                    AudioOutputUnitStop(self.unit),
                    AudioUnitUninitialize(self.unit),
                    AudioComponentInstanceDispose(self.unit),
                )
            };
            if disposed != 0 {
                tracing::warn!(
                    stopped,
                    uninitialized,
                    disposed,
                    "VoiceProcessingIO disposal failed"
                );
            }
            if !self.ctx_ptr.is_null() && (stopped == 0 || uninitialized == 0 || disposed == 0) {
                // SAFETY: A successful stop, uninitialize, or disposal prevents further callbacks.
                // This is the sole owner of the pointer created with Box::into_raw.
                unsafe { drop(Box::from_raw(self.ctx_ptr)) };
            }
        }
    }

    fn check_status(operation: &str, status: OSStatus) -> Result<(), SonloError> {
        if status == 0 {
            Ok(())
        } else {
            Err(SonloError::Audio(format!(
                "VoiceProcessingIO could not {operation} (OSStatus {status})"
            )))
        }
    }

    fn capture_byte_size(frames: u32, scratch_frames: usize) -> Option<u32> {
        if frames as usize > scratch_frames {
            return None;
        }
        frames.checked_mul(BYTES_PER_FRAME)
    }

    unsafe extern "C" fn vpio_input_callback(
        ref_con: *mut c_void,
        io_action_flags: *mut AudioUnitRenderActionFlags,
        timestamp: *const AudioTimeStamp,
        _bus: u32,
        frames: u32,
        _io_data: *mut AudioBufferList,
    ) -> OSStatus {
        // SAFETY: This is the only callback that uses the context. CoreAudio serializes input
        // callbacks for this unit, and the owner never accesses the context until teardown.
        let ctx = unsafe { &mut *ref_con.cast::<VpioCallbackCtx>() };
        ctx.state.input_callbacks.fetch_add(1, Ordering::Relaxed);
        let Some(byte_size) = capture_byte_size(frames, ctx.scratch.len()) else {
            ctx.state.record_dropped_frames(frames as usize);
            return 0;
        };
        let scratch_data = ctx.scratch.as_mut_ptr().cast();
        let mut buffers = AudioBufferList {
            mNumberBuffers: 1,
            mBuffers: [AudioBuffer {
                mNumberChannels: 1,
                mDataByteSize: byte_size,
                mData: scratch_data,
            }],
        };
        // SAFETY: CoreAudio supplies the flags and timestamp for this render. The one-buffer
        // list refers to aligned scratch storage that can hold all requested mono f32 frames.
        let status = unsafe {
            AudioUnitRender(
                ctx.unit,
                io_action_flags,
                timestamp,
                INPUT_BUS,
                frames,
                ptr::from_mut(&mut buffers),
            )
        };
        if status != 0
            || buffers.mBuffers[0].mData != scratch_data
            || buffers.mBuffers[0].mDataByteSize != byte_size
        {
            ctx.state.render_errors.fetch_add(1, Ordering::Relaxed);
            return 0;
        }
        if ctx.state.active.load(Ordering::Acquire) {
            let count = frames as usize;
            let pushed = ctx.producer.push_slice(&ctx.scratch[..count]);
            ctx.state.record_dropped_frames(count - pushed);
        }
        0
    }

    unsafe extern "C" fn vpio_silent_render_callback(
        _ref_con: *mut c_void,
        io_action_flags: *mut AudioUnitRenderActionFlags,
        _timestamp: *const AudioTimeStamp,
        _bus: u32,
        _frames: u32,
        io_data: *mut AudioBufferList,
    ) -> OSStatus {
        if !io_action_flags.is_null() {
            // SAFETY: CoreAudio supplies a writable flags word for the duration of this callback.
            unsafe { *io_action_flags |= kAudioUnitRenderAction_OutputIsSilence };
        }
        // SAFETY: CoreAudio supplies either a null pointer or a valid writable buffer list and
        // its writable audio buffers for this callback.
        unsafe { zero_output_buffers(io_data) };
        0
    }

    /// # Safety
    /// A non-null list must describe valid buffer descriptors and writable non-null data
    /// pointers for the declared sizes.
    unsafe fn zero_output_buffers(io_data: *mut AudioBufferList) {
        if io_data.is_null() {
            return;
        }
        // SAFETY: The caller supplies a valid list. Field projection avoids forming a reference
        // to the AudioBufferList and its one-element representation of the flexible array.
        let (count, buffers) = unsafe {
            (
                ptr::addr_of!((*io_data).mNumberBuffers).read() as usize,
                ptr::addr_of_mut!((*io_data).mBuffers).cast::<AudioBuffer>(),
            )
        };
        for index in 0..count {
            // SAFETY: The list has count initialized descriptors. A raw read does not borrow the
            // list or the corresponding audio data.
            let buffer = unsafe { buffers.add(index).read() };
            if !buffer.mData.is_null() && buffer.mDataByteSize != 0 {
                // SAFETY: The caller provides a writable region of exactly this byte count.
                unsafe {
                    buffer
                        .mData
                        .cast::<u8>()
                        .write_bytes(0, buffer.mDataByteSize as usize);
                };
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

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
            let mut buffer_list = BufferList {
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
                zero_output_buffers(ptr::from_mut(&mut buffer_list).cast());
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
