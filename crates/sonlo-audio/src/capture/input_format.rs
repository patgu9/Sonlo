use super::{
    enumerate_cpal_input_devices, is_bluetooth_mic_hint, qualify_input_devices, start_cpal,
    AtomicU64, CaptureBackendKind, HeapCons, Ordering, PhysicalMicCapture, SonloError,
};
use crate::platform::macos::hal_devices::{input_format, InputFormat};

/// Hardware format for a single live stream. The client may render mono float PCM.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Default))]
pub struct CaptureObservation {
    pub generation: u64,
    hardware: InputFormat,
}

impl CaptureObservation {
    pub(super) fn initial(uid: &str) -> Result<Self, SonloError> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Ok(Self {
            generation: NEXT.fetch_add(1, Ordering::Relaxed),
            hardware: hardware_format(uid)?,
        })
    }

    pub(super) fn verify(self, uid: &str, rate: u32) -> Result<(), SonloError> {
        if self.hardware.rate != rate || hardware_format(uid)? != self.hardware {
            return Err(SonloError::Audio(
                "microphone format changed during open".into(),
            ));
        }
        Ok(())
    }
}

pub(super) fn hardware_format(uid: &str) -> Result<InputFormat, SonloError> {
    input_format(uid)
        .ok_or_else(|| SonloError::Audio("cannot confirm microphone input format".into()))
}

impl PhysicalMicCapture {
    pub fn current_format(&self) -> CaptureObservation {
        self.observation
    }

    pub fn observe_format(&self) -> Result<CaptureObservation, SonloError> {
        Ok(CaptureObservation {
            generation: self.observation.generation,
            hardware: hardware_format(&self.telemetry.device_uid)?,
        })
    }

    /// Consumes the old stream before opening the same qualified microphone.
    pub fn reopen_muted(
        self,
        expected: CaptureObservation,
    ) -> Result<(Self, HeapCons<f32>), SonloError> {
        self.set_capture_active(false);
        if self.observe_format()? != expected {
            return Err(SonloError::Audio("stale microphone format".into()));
        }
        let Self {
            _backend: old_stream,
            ..
        } = self;
        drop(old_stream);
        let mut telemetry = self.telemetry;
        let uid = &telemetry.device_uid;
        let inputs = enumerate_cpal_input_devices();
        let qualified = qualify_input_devices(&inputs, &self.manifest);
        let selected = qualified
            .physical_mics
            .iter()
            .find(|mic| &mic.uid == uid && qualified.uid_reliable(uid))
            .ok_or_else(|| {
                SonloError::Audio("original microphone is no longer qualified".into())
            })?;
        let observation = CaptureObservation::initial(uid)?;
        if observation.hardware != expected.hardware {
            return Err(SonloError::Audio(
                "microphone format changed before reopen".into(),
            ));
        }
        let (started, consumer) = match telemetry.active_backend {
            CaptureBackendKind::Cpal => start_cpal(selected)?,
            kind => crate::platform::macos::vpio::CoreAudioInput::start(
                selected,
                self.binding.aec,
                kind,
            )?,
        };
        observation.verify(uid, started.sample_rate)?;
        telemetry.device_name.clone_from(&selected.name);
        telemetry.sample_rate = started.sample_rate;
        telemetry.bluetooth_mic_warning =
            is_bluetooth_mic_hint(&selected.name, started.sample_rate);
        telemetry.ducking_configured = started.ducking_configured;
        telemetry.advanced_ducking =
            started.ducking_configured && self.binding.aec.advanced_ducking;
        Ok((
            Self {
                _backend: started.backend,
                state: started.state,
                observation,
                telemetry,
                manifest: self.manifest,
                binding: self.binding,
            },
            consumer,
        ))
    }
}
