use super::{StepTier, FIRST_WINDOW_SAMPLES_24K};
use crate::xvc::FrameKind;
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Turn {
    pub id: u64,
    pub accepted: usize,
    pub processed: usize,
    pub emitted: usize,
    pub pcm: VecDeque<i16>,
    pub begun: bool,
    pub draining: bool,
    pub slow_streak: usize,
}
impl Turn {
    pub fn unprocessed(&self) -> usize {
        self.accepted - self.processed
    }
    pub fn work(&self, tier: StepTier) -> Option<(FrameKind, usize)> {
        let window = if self.processed == 0 {
            FIRST_WINDOW_SAMPLES_24K
        } else {
            tier.samples()
        };
        if self.pcm.len() >= window {
            Some((FrameKind::Step, window))
        } else if self.draining {
            Some((FrameKind::Drain, self.pcm.len()))
        } else {
            None
        }
    }
}
