use super::{
    limits::{
        StepTier, TurnFault, CANCEL_GRACE, MAX_BUFFERED_SAMPLES_24K,
        OVERLOAD_CONSECUTIVE_SLOW_STEPS, OVERLOAD_QUEUE_SAMPLES_24K, SINGLE_STEP_WATCHDOG,
    },
    turn::Turn,
    VoiceStageEvent,
};
use crate::xvc::{Frame, FrameKind as K, WorkerFault, FIRST_WINDOW};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

struct Flight {
    request: Frame,
    started: Instant,
    count: usize,
}
pub struct TurnScheduler {
    tier: StepTier,
    turns: VecDeque<Turn>,
    latest: Option<u64>,
    flight: Option<Flight>,
    cancel: Option<(u64, Instant)>,
    seq: u64,
    pub(super) events: VecDeque<VoiceStageEvent>,
    pub(super) failed: bool,
    pub(super) timings: VecDeque<Duration>,
}

impl TurnScheduler {
    pub fn new(tier: StepTier) -> Self {
        Self {
            tier,
            turns: VecDeque::new(),
            latest: None,
            flight: None,
            cancel: None,
            seq: 0,
            events: VecDeque::new(),
            failed: false,
            timings: VecDeque::new(),
        }
    }
    // Press generations increase monotonically. An older generation must still own a FIFO slot.
    fn turn(&mut self, id: u64) -> Option<&mut Turn> {
        if self.latest.is_none_or(|last| id > last) {
            self.latest = Some(id);
            self.turns.push_back(Turn {
                id,
                ..Turn::default()
            });
            return self.turns.back_mut();
        }
        self.turns.iter_mut().find(|t| t.id == id)
    }
    pub fn submit(&mut self, id: u64, pcm: Vec<i16>, now: Instant) -> Result<(), TurnFault> {
        if self.failed {
            return Err(TurnFault::Closed);
        }
        let turn = self.turn(id).ok_or(TurnFault::Closed)?;
        if turn.draining {
            return Err(TurnFault::Closed);
        }
        if pcm.len() > MAX_BUFFERED_SAMPLES_24K - turn.unprocessed() {
            self.fault(id, TurnFault::BufferCapExceeded, now);
            return Err(TurnFault::BufferCapExceeded);
        }
        turn.accepted += pcm.len();
        turn.pcm.extend(pcm);
        Ok(())
    }
    pub fn finish(&mut self, id: u64) {
        if self.failed {
            return;
        }
        let Some(t) = self.turn(id) else {
            return;
        };
        t.draining = true;
        if t.accepted == 0 {
            self.turns.retain(|t| t.id != id);
            self.events.push_back(VoiceStageEvent::Drained(id));
        }
    }
    pub fn cancel_turn(&mut self, id: u64, now: Instant) {
        self.events.retain(
            |ev| !matches!(ev,VoiceStageEvent::Audio(t,_)|VoiceStageEvent::Drained(t) if *t==id),
        );
        if let Some(index) = self.turns.iter().position(|t| t.id == id) {
            if self.turns.remove(index).is_some_and(|t| t.begun) {
                self.flight = None;
                self.cancel = Some((id, now));
            }
        }
    }
    fn fault(&mut self, id: u64, reason: TurnFault, now: Instant) {
        self.cancel_turn(id, now);
        self.events
            .push_back(VoiceStageEvent::TurnFaulted(id, reason));
    }
    pub(super) fn fail(&mut self, reason: WorkerFault) {
        self.failed = true;
        self.turns.clear();
        self.flight = None;
        self.cancel = None;
        self.events.clear();
        self.events.push_back(VoiceStageEvent::WorkerFailed(reason));
    }
    pub(super) fn dispatch(&mut self, now: Instant) -> Option<Frame> {
        // Bound completed output while the actor is busy. Cancellation always has priority.
        if self.cancel.is_none() && self.events.len() >= 4 {
            return None;
        }
        self.next_action(now)
    }
    pub fn has_work(&self) -> bool {
        self.flight.is_none()
            && (self.cancel.is_some()
                || self
                    .turns
                    .front()
                    .is_some_and(|t| t.work(self.tier).is_some()))
    }
    pub fn next_action(&mut self, now: Instant) -> Option<Frame> {
        if !self.has_work() {
            return None;
        }
        self.seq += 1;
        let frame = if let Some((id, _)) = self.cancel {
            Frame::new(K::CancelTurn, id, self.seq)
        } else {
            let t = self.turns.front_mut()?;
            let (kind, count) = t.work(self.tier)?;
            if t.begun {
                let mut f = Frame::new(kind, t.id, self.seq);
                f.real_samples = count as u32;
                if kind == K::Step && t.processed == 0 {
                    f.flags = FIRST_WINDOW;
                }
                f.payload = t.pcm.drain(..count).flat_map(i16::to_le_bytes).collect();
                f
            } else {
                t.begun = true;
                Frame::new(K::BeginTurn, t.id, self.seq)
            }
        };
        self.flight = Some(Flight {
            request: frame.reply(frame.kind),
            started: now,
            count: frame.real_samples as usize,
        });
        Some(frame)
    }
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.cancel
            .map(|(_, start)| start + CANCEL_GRACE)
            .or_else(|| {
                self.flight
                    .as_ref()
                    .map(|f| f.started + SINGLE_STEP_WATCHDOG)
            })
    }
    pub(super) fn expire(&mut self, now: Instant) -> Result<(), WorkerFault> {
        if self.deadline().is_some_and(|d| now >= d) {
            if self.cancel.is_some() {
                return Err(WorkerFault::Unresponsive);
            }
            if let Some(f) = &self.flight {
                self.fault(f.request.turn_gen, TurnFault::StepWatchdogTimeout, now);
            }
        }
        Ok(())
    }
    pub fn reply(&mut self, frame: &Frame, now: Instant) -> Result<(), WorkerFault> {
        self.expire(now)?;
        if frame.worker_epoch != 1 || frame.session_epoch != 1 || frame.kind == K::Error {
            return Err(WorkerFault::Protocol);
        }
        if self.cancel.is_some_and(|(id, _)| {
            id == frame.turn_gen
                && (frame.seq < self.seq || (frame.seq == self.seq && self.flight.is_none()))
        }) {
            return Ok(());
        }
        let f = self.flight.as_ref().ok_or(WorkerFault::Protocol)?;
        f.request.check_reply(frame)?;
        let id = frame.turn_gen;
        let kind = f.request.kind;
        if kind == K::CancelTurn && frame.kind == K::Cancelled {
            self.cancel = None;
            self.flight = None;
            return Ok(());
        }
        let t = self.turns.front_mut().ok_or(WorkerFault::Protocol)?;
        match (kind, frame.kind) {
            (K::BeginTurn, K::Ready) => self.flight = None,
            (K::Step | K::Drain, K::Audio) => {
                let n = frame.real_samples as usize;
                if n == 0 || frame.payload.len() != 2 * n {
                    return Err(WorkerFault::Protocol);
                }
                t.emitted += n;
                if t.emitted > t.processed + f.count {
                    return Err(WorkerFault::SampleCountMismatch);
                }
                let pcm = frame
                    .payload
                    .chunks_exact(2)
                    .map(|s| i16::from_le_bytes([s[0], s[1]]))
                    .collect();
                self.events.push_back(VoiceStageEvent::Audio(id, pcm));
            }
            (K::Step, K::StepDone) | (K::Drain, K::Drained) => {
                let elapsed = now.saturating_duration_since(f.started);
                t.processed += f.count;
                self.flight = None;
                if kind == K::Drain {
                    if t.emitted != t.accepted {
                        return Err(WorkerFault::SampleCountMismatch);
                    }
                    self.turns.pop_front();
                    self.events.push_back(VoiceStageEvent::Drained(id));
                } else {
                    if self.timings.len() == 4096 {
                        self.timings.pop_front();
                    }
                    self.timings.push_back(elapsed);
                    t.slow_streak = if elapsed > self.tier.duration() {
                        t.slow_streak + 1
                    } else {
                        0
                    };
                    if t.unprocessed() > OVERLOAD_QUEUE_SAMPLES_24K
                        && t.slow_streak >= OVERLOAD_CONSECUTIVE_SLOW_STEPS
                    {
                        self.fault(id, TurnFault::SustainedOverload, now);
                    }
                }
            }
            _ => return Err(WorkerFault::Protocol),
        }
        Ok(())
    }
}
