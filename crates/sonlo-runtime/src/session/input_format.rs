use super::{
    Capture, CoreStateMachine, Duration, RollingPreRollEngine, RuntimeError, SessionEvent,
    StreamingMonoResampler, TurnSession, VecDeque,
};
use ringbuf::traits::Consumer;
use ringbuf::HeapCons;
use sonlo_core::types::SonloError;

pub(super) trait MicCaptureSource: Sized {
    type Format: Eq;
    fn current(&self) -> (u64, Self::Format);
    fn observe(&self) -> Result<(u64, Self::Format), SonloError>;
    fn reopen(self, expected: Self::Format) -> Result<(Self, HeapCons<f32>), SonloError>;
    fn gate(&self, active: bool);
    fn rate(&self) -> u32;
}

use super::capture_health::{Microphone, Opened, Owner};
use sonlo_audio::capture::{AecConfig, CaptureTelemetry};

pub(super) enum ActorInput<I> {
    System(Box<Microphone>),
    Device(I),
}

impl<I: Capture> ActorInput<I> {
    pub fn system(opened: Opened, owner: Owner) -> MicInput<Self> {
        let mic = Microphone::new(opened.control, opened.telemetry, owner);
        #[cfg(target_os = "macos")]
        let mic = {
            let mut mic = mic;
            mic.format = opened.format;
            mic
        };
        MicInput::new(Self::System(Box::new(mic)), opened.consumer)
    }

    pub fn telemetry(&self) -> &CaptureTelemetry {
        match self {
            Self::System(mic) => &mic.telemetry,
            Self::Device(cap) => cap.telemetry(),
        }
    }

    pub fn report(&self, config: AecConfig) -> serde_json::Value {
        match self {
            Self::System(mic) => super::capture_report(Some((&mic.telemetry, mic.stats())), config),
            Self::Device(cap) => cap.report(config),
        }
    }
}

impl<I: Capture> MicInput<ActorInput<I>> {
    pub fn health(&mut self) -> Option<&mut Microphone> {
        match self.source.as_mut()? {
            ActorInput::System(mic) => Some(mic),
            ActorInput::Device(_) => None,
        }
    }

    pub fn read_timed(
        &mut self,
        finish: bool,
        timing: Option<&std::sync::Arc<super::TurnTiming>>,
    ) -> Vec<f32> {
        if self.health().is_some_and(|mic| mic.waiting) {
            return Vec::new();
        }
        self.read_samples(finish, timing)
    }

    pub fn begin_press(&mut self, now: Duration) {
        self.reset();
        match &mut self.source {
            Some(ActorInput::System(mic)) => mic.begin_press(now, &mut self.consumer),
            Some(ActorInput::Device(cap)) => cap.set_capture_active(true),
            None => {}
        }
    }

    pub fn cancel(&mut self) {
        self.set_capture_active(false);
        if let Some(cap) = self.health() {
            cap.cancel();
        }
        self.reset();
    }

    pub fn failed(&self) -> bool {
        matches!(&self.source, Some(ActorInput::Device(cap)) if cap.failed())
    }

    pub fn replace_consumer(&mut self, consumer: HeapCons<f32>) {
        self.resampler =
            StreamingMonoResampler::new(self.source.as_ref().expect("opened").rate(), 16_000);
        self.consumer = consumer;
        self.phase = Phase::Steady;
    }
}

impl<I: Capture> MicCaptureSource for ActorInput<I> {
    #[cfg(target_os = "macos")]
    type Format = Option<sonlo_audio::capture::CaptureObservation>;
    #[cfg(not(target_os = "macos"))]
    type Format = ();

    fn current(&self) -> (u64, Self::Format) {
        #[cfg(target_os = "macos")]
        {
            let format = match self {
                Self::System(mic) => mic.format,
                Self::Device(_) => None,
            };
            (format.map_or(0, |f| f.generation), format)
        }
        #[cfg(not(target_os = "macos"))]
        (0, ())
    }

    fn observe(&self) -> Result<(u64, Self::Format), SonloError> {
        #[cfg(target_os = "macos")]
        if let Self::System(mic) = self {
            let format = mic.observe()?;
            return Ok((format.map_or(0, |f| f.generation), format));
        }
        Ok(self.current())
    }

    fn reopen(self, expected: Self::Format) -> Result<(Self, HeapCons<f32>), SonloError> {
        #[cfg(target_os = "macos")]
        if let (Self::System(mut mic), Some(format)) = (self, expected) {
            let consumer = mic.reopen(format)?;
            return Ok((Self::System(mic), consumer));
        }
        #[cfg(not(target_os = "macos"))]
        let () = expected;
        Err(SonloError::Audio("format observation unavailable".into()))
    }

    fn gate(&self, active: bool) {
        match self {
            Self::System(mic) => mic.set_capture_active(active),
            Self::Device(cap) => cap.set_capture_active(active),
        }
    }
    fn rate(&self) -> u32 {
        self.telemetry().sample_rate
    }
}

#[derive(PartialEq, Eq)]
enum Phase {
    Steady,
    DeferredUntilRelease,
}

pub(super) struct MicInput<S> {
    pub(super) source: Option<S>,
    pub(super) consumer: HeapCons<f32>,
    resampler: StreamingMonoResampler,
    phase: Phase,
}

impl<S: MicCaptureSource> MicInput<S> {
    pub(super) fn new(source: S, consumer: HeapCons<f32>) -> Self {
        Self {
            resampler: StreamingMonoResampler::new(source.rate(), 16_000),
            source: Some(source),
            consumer,
            phase: Phase::Steady,
        }
    }

    pub(super) fn set_capture_active(&self, active: bool) {
        if let Some(source) = &self.source {
            source.gate(active && self.phase == Phase::Steady);
        }
    }

    pub(super) fn reset(&mut self) {
        while self.consumer.try_pop().is_some() {}
        self.resampler.reset();
    }

    /// A deferred press stays invalid even if the hardware switches back before release.
    pub(super) fn refresh(&mut self, held: bool) -> Result<bool, RuntimeError> {
        if held && self.phase == Phase::DeferredUntilRelease {
            return Ok(false);
        }
        let source = self
            .source
            .as_ref()
            .expect("live until terminal audio error");
        let (generation, current) = source.current();
        let (observed_generation, observed) = source.observe().map_err(|err| {
            source.gate(false);
            RuntimeError::Audio(err.to_string())
        })?;
        if generation != observed_generation {
            return Ok(self.phase == Phase::DeferredUntilRelease);
        }
        if self.phase == Phase::Steady && current == observed {
            return Ok(false);
        }

        self.set_capture_active(false);
        self.phase = Phase::DeferredUntilRelease;
        self.reset();
        if !held {
            let source = self.source.take().expect("live source");
            let (next, consumer) = source
                .reopen(observed)
                .map_err(|err| RuntimeError::Audio(err.to_string()))?;
            *self = Self::new(next, consumer);
        }
        Ok(true)
    }

    pub(super) fn deferred(&self) -> bool {
        self.phase == Phase::DeferredUntilRelease
    }

    #[cfg(test)]
    pub(super) fn read(&mut self, finish: bool) -> Vec<f32> {
        self.read_samples(finish, None)
    }

    fn read_samples(
        &mut self,
        finish: bool,
        timing: Option<&std::sync::Arc<super::TurnTiming>>,
    ) -> Vec<f32> {
        if self.phase == Phase::DeferredUntilRelease {
            return Vec::new();
        }
        let mut raw = Vec::new();
        while let Some(sample) = self.consumer.try_pop() {
            if raw.is_empty() {
                if let Some(t) = timing {
                    t.capture.get_or_init(std::time::Instant::now);
                }
            }
            raw.push(sample);
        }
        let mut out = self.resampler.push(&raw);
        if finish {
            out.extend(self.resampler.flush());
        }
        out
    }
}

pub(super) fn discard_input<T>(
    preroll: &mut RollingPreRollEngine,
    active: &mut Option<TurnSession<T>>,
    draining: &mut VecDeque<TurnSession<T>>,
    mut cancel: impl FnMut(TurnSession<T>),
) {
    preroll.reset_idle();
    if let Some(turn) = active.take() {
        cancel(turn);
    }
    for index in (0..draining.len()).rev() {
        if !draining[index].pending_uplink.is_empty() {
            cancel(draining.remove(index).expect("existing draining turn"));
        }
    }
}

pub(super) fn discard_turn(
    sm: &mut CoreStateMachine,
    turn_gen: u64,
    now: Duration,
    state_transitions: &mut Vec<String>,
    on_event: &mut impl FnMut(SessionEvent),
) {
    let previous = sm.state();
    sm.discard_input_turn(turn_gen, now);
    if sm.state() != previous {
        state_transitions.push(sm.state().canonical_label().to_string());
        on_event(SessionEvent::SilentDiscard { state: sm.state() });
    }
}

pub(super) fn release_discarded(sm: &mut CoreStateMachine, now: Duration) {
    sm.discard_input_turn(sm.active_turn_gen(), now);
    sm.on_ptt_up(now);
}

#[cfg(test)]
mod tests;
