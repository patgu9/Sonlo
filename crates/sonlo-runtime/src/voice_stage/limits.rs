use std::time::Duration;
pub const FIRST_WINDOW_SAMPLES_24K: usize = 5760;
pub const MAX_BUFFERED_SAMPLES_24K: usize = 84000;
pub const OVERLOAD_QUEUE_SAMPLES_24K: usize = 60000;
pub const OVERLOAD_CONSECUTIVE_SLOW_STEPS: usize = 3;
pub const SINGLE_STEP_WATCHDOG: Duration = Duration::from_millis(700);
pub const CANCEL_GRACE: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StepTier {
    #[default]
    LowLatency160,
    Steady200,
}
impl StepTier {
    pub const fn ms(self) -> u64 {
        match self {
            Self::LowLatency160 => 160,
            Self::Steady200 => 200,
        }
    }
    pub const fn duration(self) -> Duration {
        Duration::from_millis(self.ms())
    }
    pub const fn samples(self) -> usize {
        self.ms() as usize * 24
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TurnFault {
    #[error("voice buffer cap exceeded")]
    BufferCapExceeded,
    #[error("voice step timed out")]
    StepWatchdogTimeout,
    #[error("sustained voice overload")]
    SustainedOverload,
    #[error("voice turn closed")]
    Closed,
    #[error("playback backpressure")]
    PlaybackFull,
}
