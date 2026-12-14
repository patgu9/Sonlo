//! Physical microphone capture and AEC backend selection.

use std::sync::atomic::{AtomicU64, Ordering};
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
use crate::platform::{current_aec_capability, PlatformAecCapability};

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
    AuHal,
    VoiceProcessingIo,
    Cpal,
}

impl CaptureBackendKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::VoiceProcessingIo => "voice_processing_io",
            Self::AuHal => "au_hal",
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

fn open_capture<T>(
    plan: &CapturePlan,
    bind_uid: bool,
    mut open: impl FnMut(CaptureBackendKind) -> Result<T, SonloError>,
) -> Result<(T, Option<String>), SonloError> {
    use CaptureBackendKind::{AuHal, Cpal, VoiceProcessingIo};

    let non_aec_backend = if bind_uid { AuHal } else { Cpal };
    if plan.backend != VoiceProcessingIo {
        return open(non_aec_backend).map(|capture| (capture, None));
    }
    match open(VoiceProcessingIo) {
        Ok(capture) => Ok((capture, None)),
        Err(error) if plan.allow_fallback_to_cpal => {
            tracing::warn!(%error, backend = non_aec_backend.as_str(), "VoiceProcessingIO unavailable");
            Ok((open(non_aec_backend)?, Some(error.to_string())))
        }
        Err(error) => Err(error),
    }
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
    SystemDefault,
    ExactUid(String),
    ExactName(String),
    NameContains(String),
}

fn capture_input<'a>(
    qualified: &'a QualifiedDevices,
    selector: Option<&MicSelector>,
) -> Result<&'a AudioDeviceInfo, SonloError> {
    let selected = select_qualified_physical_mic(qualified, selector)?;
    if cfg!(target_os = "macos") && !qualified.uid_reliable(&selected.uid) {
        return Err(SonloError::Audio(
            "cannot uniquely identify the selected Core Audio input".into(),
        ));
    }
    Ok(selected)
}

pub fn select_qualified_physical_mic<'a>(
    qualified: &'a QualifiedDevices,
    selector: Option<&MicSelector>,
) -> Result<&'a AudioDeviceInfo, SonloError> {
    match selector {
        Some(MicSelector::ExactUid(uid)) => {
            let mut matches = qualified.physical_mics.iter().filter(|mic| mic.uid == *uid);
            matches
                .next()
                .filter(|mic| qualified.uid_reliable(&mic.uid) && matches.next().is_none())
                .ok_or_else(|| {
                    SonloError::Audio("fixed microphone unavailable or ambiguous".into())
                })
        }
        Some(MicSelector::SystemDefault) => {
            let mut defaults = qualified
                .physical_mics
                .iter()
                .filter(|mic| mic.is_default_input);
            defaults
                .next()
                .filter(|_| qualified.default_input_error.is_none() && defaults.next().is_none())
                .ok_or_else(|| SonloError::Audio("no unique qualified default input".into()))
        }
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

#[derive(Clone, Default)]
pub struct CaptureControl(Arc<CaptureState>);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CaptureProgress {
    pub sequence: u64,
    pub consecutive_errors: u16,
}

impl CaptureControl {
    pub fn progress(&self) -> CaptureProgress {
        let word = self.0.progress.load(Ordering::Acquire);
        CaptureProgress {
            sequence: word >> 16,
            consecutive_errors: word as u16,
        }
    }

    pub fn set_capture_active(&self, active: bool) {
        if active {
            self.0.open();
        } else {
            self.0.gate.fetch_and(!OPEN, Ordering::AcqRel);
        }
    }

    /// The session is the sole gate controller. Retry on the next tick if an old
    /// publisher still owns the ring. Its release orders both PCM and progress.
    pub fn try_begin_press(&self, consumer: &mut HeapCons<f32>) -> Option<CaptureProgress> {
        use ringbuf::traits::Consumer;
        if self.0.gate.load(Ordering::Acquire) & (OPEN | WRITING) != 0 {
            return None;
        }
        consumer.clear();
        Some(self.0.open())
    }

    pub fn stats(&self) -> CaptureRuntimeStats {
        CaptureRuntimeStats {
            input_callbacks: self.0.input_callbacks.load(Ordering::Relaxed),
            dropped_frames: self.0.dropped_frames.load(Ordering::Relaxed),
            render_errors: self.0.render_errors.load(Ordering::Relaxed),
        }
    }
}

const OPEN: u64 = 1;
const WRITING: u64 = 2;
const NEXT_PRESS: u64 = 4;
const ERROR_MASK: u64 = u16::MAX as u64;

#[derive(Clone)]
pub struct CaptureBinding {
    uid: String,
    backend: CaptureBackendKind,
    aec: AecConfig,
    stable: bool,
}

fn requalify<'a>(
    inputs: &'a [AudioDeviceInfo],
    uid: &str,
    stable: bool,
    manifest: &DeviceManifest,
) -> Option<&'a AudioDeviceInfo> {
    if !stable || uid.trim().is_empty() {
        return None;
    }
    let mut matches = inputs.iter().filter(|input| input.uid == uid);
    let selected = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    qualify_input_devices(inputs, manifest)
        .physical_mics
        .contains(selected)
        .then_some(selected)
}

fn publish_cpal<T: SizedSample>(
    state: &CaptureState,
    producer: &mut ringbuf::HeapProd<f32>,
    samples: &[T],
    channels: usize,
) where
    f32: FromSample<T>,
{
    publish_cpal_with(state, producer, samples, channels, || {});
}

fn publish_cpal_with<T: SizedSample>(
    state: &CaptureState,
    producer: &mut ringbuf::HeapProd<f32>,
    samples: &[T],
    channels: usize,
    before_push: impl FnOnce(),
) where
    f32: FromSample<T>,
{
    let ticket = state.ticket();
    state.input_callbacks.fetch_add(1, Ordering::Relaxed);
    if samples.len() >= channels {
        state.publish(ticket, || {
            before_push();
            let frames = samples.chunks_exact(channels);
            let count = frames.len();
            let pushed = producer.push_iter(frames.map(|frame| frame[0].to_sample::<f32>()));
            state.record_dropped_frames(count - pushed);
        });
    }
}

#[derive(Default)]
pub(crate) struct CaptureState {
    // One snapshot preserves errors after the most recent success between actor ticks.
    progress: AtomicU64,
    gate: AtomicU64,
    pub(crate) input_callbacks: AtomicU64,
    pub(crate) dropped_frames: AtomicU64,
    pub(crate) render_errors: AtomicU64,
}

impl CaptureState {
    pub(crate) fn ticket(&self) -> u64 {
        self.gate.load(Ordering::Acquire)
    }

    fn open(&self) -> CaptureProgress {
        let gate = self.ticket();
        let sequence = self.progress.load(Ordering::Acquire) >> 16;
        if gate & (OPEN | WRITING) == 0 {
            self.progress.store(sequence << 16, Ordering::Relaxed);
            self.gate
                .store(gate.wrapping_add(NEXT_PRESS) | OPEN, Ordering::Release);
        }
        CaptureProgress {
            sequence,
            consecutive_errors: 0,
        }
    }

    // A close clears OPEN without revoking an in-flight writer's exclusive access.
    // A stale ticket cannot claim the ring after a new generation opens.
    fn claim(&self, ticket: u64) -> bool {
        ticket & (OPEN | WRITING) == OPEN
            && self
                .gate
                .compare_exchange(
                    ticket,
                    ticket | WRITING,
                    Ordering::Acquire,
                    Ordering::Relaxed,
                )
                .is_ok()
    }

    pub(crate) fn publish(&self, ticket: u64, push: impl FnOnce()) {
        if self.claim(ticket) {
            push();
            let word = self.progress.load(Ordering::Relaxed);
            self.progress.store(
                (word & !ERROR_MASK).wrapping_add(1 << 16),
                Ordering::Release,
            );
            self.gate.fetch_and(!WRITING, Ordering::Release);
        }
    }

    pub(crate) fn record_error(&self) {
        self.record_render_error(self.ticket());
    }

    pub(crate) fn record_render_error(&self, ticket: u64) {
        self.render_errors.fetch_add(1, Ordering::Relaxed);
        if self.claim(ticket) {
            let word = self.progress.load(Ordering::Relaxed);
            if word & ERROR_MASK != ERROR_MASK {
                self.progress.store(word + 1, Ordering::Release);
            }
            self.gate.fetch_and(!WRITING, Ordering::Release);
        }
    }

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
    CoreAudio {
        kind: CaptureBackendKind,
        _unit: crate::platform::macos::vpio::CoreAudioInput,
    },
}

pub(crate) struct StartedCapture {
    pub(crate) backend: CaptureBackend,
    pub(crate) state: Arc<CaptureState>,
    pub(crate) sample_rate: u32,
    pub(crate) ducking_configured: bool,
}

#[cfg(target_os = "macos")]
mod input_format;
#[cfg(target_os = "macos")]
pub use input_format::CaptureObservation;

/// Owns the selected physical microphone stream and releases it on drop.
pub struct PhysicalMicCapture {
    _backend: CaptureBackend,
    state: Arc<CaptureState>,
    telemetry: CaptureTelemetry,
    binding: CaptureBinding,
    #[cfg(target_os = "macos")]
    observation: CaptureObservation,
    #[cfg(target_os = "macos")]
    manifest: DeviceManifest,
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
        let selected = capture_input(&qualified, selector)?;
        let bind_uid = matches!(selector, Some(MicSelector::ExactUid(_)))
            || (cfg!(target_os = "macos") && matches!(selector, Some(MicSelector::SystemDefault)));
        Self::open(selected, manifest, aec, bind_uid, None)
    }

    pub fn start_uid(
        uid: &str,
        follow_default: bool,
        manifest: &DeviceManifest,
        aec: AecConfig,
    ) -> Result<(Self, HeapCons<f32>), SonloError> {
        let qualified = qualify_input_devices(&enumerate_cpal_input_devices(), manifest);
        let selected = capture_input(&qualified, Some(&MicSelector::ExactUid(uid.to_owned())))?;
        if (follow_default && !selected.is_default_input) || qualified.default_input_error.is_some()
        {
            return Err(SonloError::Audio("input unavailable".into()));
        }
        Self::open(selected, manifest, aec, true, None)
    }

    pub fn binding(&self) -> &CaptureBinding {
        &self.binding
    }

    pub fn control(&self) -> CaptureControl {
        CaptureControl(Arc::clone(&self.state))
    }

    pub fn reopen_same(
        binding: &CaptureBinding,
        manifest: &DeviceManifest,
    ) -> Result<(Self, HeapCons<f32>), SonloError> {
        let inputs = enumerate_cpal_input_devices();
        let selected = requalify(&inputs, &binding.uid, binding.stable, manifest)
            .ok_or_else(|| SonloError::Audio("Original microphone unavailable".into()))?;
        Self::open(
            selected,
            manifest,
            binding.aec,
            binding.backend == CaptureBackendKind::AuHal,
            Some(binding.backend),
        )
    }

    fn open(
        selected: &AudioDeviceInfo,
        manifest: &DeviceManifest,
        aec: AecConfig,
        bind_uid: bool,
        pinned: Option<CaptureBackendKind>,
    ) -> Result<(Self, HeapCons<f32>), SonloError> {
        let output = inspect_default_output_device();
        let output_route = output
            .as_ref()
            .map_or(OutputRouteKind::Unknown, |d| d.route_kind);
        let plan = if let Some(backend) = pinned {
            CapturePlan {
                backend,
                allow_fallback_to_cpal: false,
                reason: "Reopened original microphone backend".into(),
            }
        } else {
            resolve_capture_plan_for_capability(&aec, output_route, current_aec_capability())?
        };

        #[cfg(target_os = "macos")]
        let observation = CaptureObservation::initial(&selected.uid)?;
        #[cfg(not(target_os = "macos"))]
        let _ = manifest;
        let ((started, consumer), fallback_reason) =
            open_capture(&plan, bind_uid, |kind| match kind {
                CaptureBackendKind::Cpal => start_cpal(selected),
                #[cfg(target_os = "macos")]
                _ => crate::platform::macos::vpio::CoreAudioInput::start(selected, aec, kind),
                #[cfg(not(target_os = "macos"))]
                _ => Err(SonloError::Audio("Core Audio requires macOS".into())),
            })?;
        let StartedCapture {
            backend,
            state,
            sample_rate,
            ducking_configured,
        } = started;
        #[cfg(target_os = "macos")]
        observation.verify(&selected.uid, sample_rate)?;
        let active_backend = match backend {
            CaptureBackend::Cpal { .. } => CaptureBackendKind::Cpal,
            #[cfg(target_os = "macos")]
            CaptureBackend::CoreAudio { kind, .. } => kind,
        };
        let aec_enabled = active_backend == CaptureBackendKind::VoiceProcessingIo;
        Ok((
            Self {
                _backend: backend,
                #[cfg(target_os = "macos")]
                observation,
                #[cfg(target_os = "macos")]
                manifest: manifest.clone(),
                binding: CaptureBinding {
                    uid: selected.uid.clone(),
                    backend: active_backend,
                    aec,
                    stable: cfg!(target_os = "macos"),
                },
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
        self.control().set_capture_active(active);
    }

    /// The session is the sole gate controller. Retry next tick if an old writer is still active.
    pub fn try_begin_press(&self, consumer: &mut HeapCons<f32>) -> bool {
        self.control().try_begin_press(consumer).is_some()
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
        self.control().stats()
    }
}

fn find_cpal_input_device(selected_name: &str) -> Result<cpal::Device, SonloError> {
    let mut devices = cpal::default_host()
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
    #[cfg(target_os = "macos")]
    if !input_format::hardware_format(&selected.uid)?.matches_cpal(&config) {
        return Err(SonloError::Audio(
            "CPAL input format does not match HAL".into(),
        ));
    }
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
            publish_cpal(&callback_state, &mut producer, samples, channels);
        },
        move |_error| {
            error_state.record_error();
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
    /// [TC-AUD-069] A paused publisher must finish before the next press opens.
    #[test]
    fn cpal_repress_waits_for_old_writer() {
        use ringbuf::traits::Consumer;
        let control = CaptureControl::default();
        let state = &control.0;
        let (mut producer, mut consumer) = HeapRb::<f32>::new(8).split();
        assert!(control.try_begin_press(&mut consumer).is_some());
        publish_cpal_with(state, &mut producer, &[0.75_f32], 1, || {
            control.set_capture_active(false);
            assert!(
                control.try_begin_press(&mut consumer).is_none(),
                "old writer still owns the ring"
            );
        });
        assert!(control.try_begin_press(&mut consumer).is_some());
        assert_eq!(consumer.try_pop(), None);
        publish_cpal_with(state, &mut producer, &[-0.5_f32], 1, || {});
        assert_eq!(consumer.try_pop(), Some(-0.5));
    }

    use super::*;
    use crate::devices::{qualify_input_devices, qualify_with_uid_support};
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

    /// [TC-AUD-066] Backend provenance determines whether a unique UID can be pinned.
    #[test]
    fn capture_uid_backend_capability_controls_pinning() {
        let manifest = load_device_manifest().expect("valid microphone fixture");
        let qualified = qualify_input_devices(&[input("USB", "USB", true)], &manifest);
        let selector = MicSelector::ExactUid("USB".into());
        assert_eq!(
            select_qualified_physical_mic(&qualified, Some(&selector)).is_ok(),
            cfg!(target_os = "macos")
        );
    }

    /// [TC-AUD-066] HAL must resolve a single identity before opening any input.
    #[cfg(target_os = "macos")]
    #[test]
    fn capture_uid_missing_blocks_legacy_and_default_opens() {
        let manifest = load_device_manifest().expect("valid microphone fixture");
        let mut mic = input("", "USB", true);
        let missing = qualify_input_devices(std::slice::from_ref(&mic), &manifest);
        mic.uid = "B".into();
        let valid = qualify_input_devices(&[mic], &manifest);
        for selector in [
            None,
            Some(MicSelector::SystemDefault),
            Some(MicSelector::ExactName("USB".into())),
            Some(MicSelector::NameContains("usb".into())),
        ] {
            assert!(capture_input(&valid, selector.as_ref()).is_ok());
            assert!(capture_input(&missing, selector.as_ref()).is_err());
        }
    }

    /// [TC-AUD-066] A duplicate HAL UID cannot identify the default for VPIO.
    #[cfg(target_os = "macos")]
    #[test]
    fn capture_uid_duplicate_rejects_default_even_with_filtered_peer() {
        let manifest = load_device_manifest().expect("valid microphone fixture");
        let mic = input("B", "USB", true);
        let peer = input("B", &manifest.visible_device_name, false);
        let qualified = qualify_input_devices(&[mic, peer], &manifest);
        assert_eq!(qualified.physical_mics.len(), 1);
        assert!(capture_input(&qualified, Some(&MicSelector::SystemDefault)).is_err());
    }

    /// [TC-AUD-066] Only unique raw HAL identities survive qualification.
    #[test]
    fn physical_mic_uid_reconnect_restores_only_original_device() {
        let manifest = load_device_manifest().expect("valid microphone fixture");
        let a = input("A", "USB", true);
        let mut b = input(" B ", "USB", false);
        let selector = MicSelector::ExactUid(" B ".into());
        let select = |devices: &[AudioDeviceInfo], choice: &MicSelector| {
            select_qualified_physical_mic(
                &qualify_with_uid_support(devices, &manifest, true),
                Some(choice),
            )
            .cloned()
        };
        assert_eq!(
            select(&[a.clone(), b.clone()], &selector).expect("valid microphone fixture"),
            b
        );
        assert_eq!(
            select(&[a.clone(), b.clone()], &MicSelector::SystemDefault)
                .expect("valid microphone fixture"),
            a
        );
        assert!(select(std::slice::from_ref(&b), &MicSelector::SystemDefault).is_err());
        assert!(select(std::slice::from_ref(&a), &selector).is_err());
        let untrusted = qualify_with_uid_support(std::slice::from_ref(&a), &manifest, false);
        assert!(!untrusted.uid_reliable("A"));
        let fixed = MicSelector::ExactUid("A".into());
        assert!(select_qualified_physical_mic(&untrusted, Some(&fixed)).is_err());
        assert!(select(std::slice::from_ref(&b), &MicSelector::ExactUid("B".into())).is_err());
        for conflict in [
            b.clone(),
            input(" B ", &manifest.visible_device_name, false),
        ] {
            let raw = [b.clone(), conflict];
            assert!(!qualify_with_uid_support(&raw, &manifest, true).uid_reliable(&b.uid));
            assert!(select(&raw, &selector).is_err());
        }
        b.name = " B ".into();
        assert_eq!(
            select(&[b.clone(), a], &selector).expect("valid microphone fixture"),
            b
        );
        b.uid = "  ".into();
        assert!(
            !qualify_with_uid_support(std::slice::from_ref(&b), &manifest, true)
                .uid_reliable(&b.uid)
        );
        assert!(select(&[b], &MicSelector::ExactUid("  ".into())).is_err());
    }

    /// [TC-AUD-067] Fixed inputs cannot degrade to a name lookup.
    #[test]
    fn capture_uid_fallback_preserves_hal_binding() {
        use CaptureBackendKind::{AuHal, Cpal, VoiceProcessingIo};
        let mut plan = CapturePlan {
            backend: Cpal,
            allow_fallback_to_cpal: false,
            reason: String::new(),
        };
        assert_eq!(
            open_capture(&plan, true, Ok).expect("valid microphone fixture"),
            (AuHal, None)
        );
        assert_eq!(
            open_capture(&plan, false, Ok).expect("valid microphone fixture"),
            (Cpal, None)
        );
        plan.backend = VoiceProcessingIo;
        assert_eq!(
            open_capture(&plan, true, Ok).expect("valid microphone fixture"),
            (VoiceProcessingIo, None)
        );
        let unavailable = |kind| {
            if kind == VoiceProcessingIo {
                Err(SonloError::Audio("missing".into()))
            } else {
                Ok(kind)
            }
        };
        assert!(open_capture(&plan, true, unavailable).is_err());
        plan.allow_fallback_to_cpal = true;
        assert!(matches!(
            open_capture(&plan, true, unavailable),
            Ok((AuHal, Some(_)))
        ));
        assert!(matches!(
            open_capture(&plan, false, unavailable),
            Ok((Cpal, Some(_)))
        ));
        assert!(open_capture(&plan, true, |kind| if kind == Cpal {
            Ok(kind)
        } else {
            Err(SonloError::Audio("binding".into()))
        })
        .is_err());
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
        let unit = crate::platform::macos::vpio::CoreAudioInput::new(
            CaptureBackendKind::VoiceProcessingIo,
        )
        .expect("VoiceProcessingIO component should instantiate");
        let aec = AecConfig::default();
        let ducking_configured = unit
            .configure_voice_processing(aec)
            .expect("VPIO voice processing configuration should succeed");
        let state = Arc::new(CaptureState::default());
        let capture = PhysicalMicCapture {
            observation: CaptureObservation::default(),
            manifest: load_device_manifest().expect("valid manifest fixture"),
            _backend: CaptureBackend::CoreAudio {
                _unit: unit,
                kind: CaptureBackendKind::VoiceProcessingIo,
            },
            binding: CaptureBinding {
                uid: "test-mic".into(),
                backend: CaptureBackendKind::VoiceProcessingIo,
                aec,
                stable: true,
            },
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
                CaptureBackend::CoreAudio { _unit: unit, .. } => unit.mute_output_property(),
                CaptureBackend::Cpal { .. } => unreachable!("expected VoiceProcessingIo backend"),
            }
        };

        assert!(
            capture.state.ticket() & OPEN == 0,
            "capture gate must start closed after VPIO configuration"
        );
        assert_eq!(
            mute_output(&capture),
            Ok(0),
            "VPIO MuteOutput must remain 0 after configure_voice_processing to avoid process-wide CoreAudio input mute"
        );

        capture.set_capture_active(true);
        assert!(capture.state.ticket() & OPEN != 0);
        assert_eq!(
            mute_output(&capture),
            Ok(0),
            "VPIO MuteOutput must remain 0 when capture gate opens"
        );

        capture.set_capture_active(false);
        assert_eq!(capture.state.ticket() & OPEN, 0);
        assert_eq!(
            mute_output(&capture),
            Ok(0),
            "VPIO MuteOutput must remain 0 when capture gate closes"
        );
    }
    impl CaptureControl {
        #[cfg(target_os = "macos")]
        pub(crate) fn fixture_arc(&self) -> Arc<CaptureState> {
            self.0.clone()
        }

        #[cfg(target_os = "macos")]
        pub(crate) fn fixture_state(&self) -> &CaptureState {
            &self.0
        }
    }

    /// [TC-AUD-066] Only complete active frames advance capture, even on overflow.
    #[test]
    fn capture_health_cpal_counts_silence_and_resets_only_on_valid_frames() {
        let control = CaptureControl::default();
        let state = &control.0;
        let (mut producer, _) = HeapRb::<f32>::new(1).split();
        publish_cpal(state, &mut producer, &[0.0_f32; 2], 2);
        state.record_error();
        assert_eq!(control.progress(), CaptureProgress::default());
        control.set_capture_active(true);
        state.record_error();
        publish_cpal(state, &mut producer, &[0.0_f32], 2);
        publish_cpal(state, &mut producer, &[] as &[f32], 2);
        assert_eq!(
            control.progress(),
            CaptureProgress {
                sequence: 0,
                consecutive_errors: 1
            }
        );
        publish_cpal(state, &mut producer, &[0.0_f32; 2], 2);
        assert_eq!(
            control.progress(),
            CaptureProgress {
                sequence: 1,
                consecutive_errors: 0
            }
        );
        publish_cpal(state, &mut producer, &[0.0_f32; 4], 2);
        for _ in 0..3 {
            state.record_error();
        }
        assert_eq!(
            control.progress(),
            CaptureProgress {
                sequence: 2,
                consecutive_errors: 3
            }
        );
        assert_eq!(state.dropped_frames.load(Ordering::Relaxed), 2);
        assert_eq!(state.render_errors.load(Ordering::Relaxed), 5);
        control.set_capture_active(false);
        control.set_capture_active(true);
        assert_eq!(control.progress().consecutive_errors, 0);
    }

    /// [TC-AUD-067] Raw identity must be unique before anti-loopback qualification.
    #[test]
    fn capture_health_reopen_rejects_unstable_duplicate_missing_and_loopback_inputs() {
        let manifest = load_device_manifest().expect("manifest");
        let mut inputs = vec![
            input("other", "Previous name", true),
            input("pin", "Renamed", false),
        ];
        assert_eq!(requalify(&inputs, "pin", true, &manifest), Some(&inputs[1]));
        assert!(requalify(&inputs, "missing", true, &manifest).is_none());
        assert!(requalify(&inputs, "pin", false, &manifest).is_none());
        assert!(requalify(&[input("", "Unknown", true)], "", true, &manifest).is_none());
        let mut excluded = input("pin", "Aggregate", false);
        excluded.is_aggregate = true;
        excluded
            .sub_device_uids
            .push(manifest.main_device_uid.clone());
        inputs.push(excluded);
        assert!(requalify(&inputs, "pin", true, &manifest).is_none());
        inputs.remove(1);
        assert!(requalify(&inputs, "pin", true, &manifest).is_none());
    }
    /// [TC-AUD-069] A publisher preempted just before push cannot feed a later press.
    #[test]
    fn capture_health_cpal_repress_waits_for_old_publication() {
        use ringbuf::traits::Consumer;
        let control = CaptureControl::default();
        let (mut producer, mut consumer) = HeapRb::<f32>::new(8).split();
        control.set_capture_active(true);
        let mut early = None;
        publish_cpal_with(&control.0, &mut producer, &[0.75_f32], 1, || {
            control.set_capture_active(false);
            early = control.try_begin_press(&mut consumer);
        });
        assert_eq!(early, None, "old publisher still owns the ring");
        let baseline = control.try_begin_press(&mut consumer).expect("quiescent");
        assert_eq!(control.progress(), baseline);
        assert_eq!(baseline.consecutive_errors, 0);
        assert_eq!(consumer.try_pop(), None);
        publish_cpal(&control.0, &mut producer, &[-0.5_f32], 1);
        assert_eq!(consumer.try_pop(), Some(-0.5));
        assert_eq!(control.progress().sequence, baseline.sequence + 1);
    }
}
