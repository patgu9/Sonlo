//! Optional per-turn processing of translated 24 kHz mono PCM.

use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot, Semaphore};

#[derive(Debug, thiserror::Error)]
#[error("voice processing failed")]
pub struct VoiceError;

pub trait VoiceProcessor: Send {
    fn process(&mut self, pcm: &[i16]) -> Result<Vec<i16>, VoiceError>;
    fn finish(&mut self) -> Result<Vec<i16>, VoiceError>;
}

pub struct VoiceLimits {
    pub workers: usize,
    pub blocks: usize,
    pub samples: usize,
    pub timeout: Duration,
}

impl Default for VoiceLimits {
    fn default() -> Self {
        Self {
            workers: 2,
            blocks: 16,
            samples: 24_000,
            timeout: Duration::from_millis(250),
        }
    }
}

pub struct VoiceStage {
    factory: Arc<dyn Fn() -> Result<Box<dyn VoiceProcessor>, VoiceError> + Send + Sync>,
    limits: VoiceLimits,
    permits: Arc<Semaphore>,
}

impl VoiceStage {
    pub fn new(
        factory: impl Fn() -> Result<Box<dyn VoiceProcessor>, VoiceError> + Send + Sync + 'static,
        limits: VoiceLimits,
    ) -> Self {
        Self {
            factory: Arc::new(factory),
            permits: Arc::new(Semaphore::new(limits.workers.min(Semaphore::MAX_PERMITS))),
            limits,
        }
    }
}

struct Job {
    pcm: Option<Vec<i16>>,
    deadline: Instant,
    reply: oneshot::Sender<Vec<i16>>,
}

struct Pending {
    deadline: Instant,
    reply: oneshot::Receiver<Vec<i16>>,
    last: bool,
}

impl VoiceStage {
    fn spawn(&self) -> Result<mpsc::Sender<Job>, VoiceError> {
        let permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| VoiceError)?;
        let capacity = self
            .limits
            .blocks
            .saturating_add(1)
            .min(Semaphore::MAX_PERMITS);
        let (tx, mut rx) = mpsc::channel::<Job>(capacity);
        let factory = self.factory.clone();
        let max_samples = self.limits.samples;
        std::thread::Builder::new()
            .name("sonlo-voice".into())
            .spawn(move || {
                let _permit = permit;
                let Some(mut job) = rx.blocking_recv() else {
                    return;
                };
                if job.reply.is_closed() || Instant::now() >= job.deadline {
                    return;
                }
                let Ok(mut processor) = factory() else { return };
                loop {
                    if job.reply.is_closed() || Instant::now() >= job.deadline {
                        break;
                    }
                    let output = match &job.pcm {
                        Some(pcm) => processor.process(pcm),
                        None => processor.finish(),
                    };
                    let Ok(mut pcm) = output else { break };
                    if pcm.len() > max_samples || Instant::now() >= job.deadline {
                        break;
                    }
                    if pcm.capacity() > max_samples {
                        pcm.shrink_to_fit();
                    }
                    if job.reply.send(pcm).is_err() || job.pcm.is_none() {
                        break;
                    }
                    let Some(next) = rx.blocking_recv() else {
                        break;
                    };
                    job = next;
                }
            })
            .map_err(|_| VoiceError)?;
        Ok(tx)
    }
}

#[derive(Default)]
pub(crate) struct VoiceTurn {
    // Dropping the receivers invalidates queued work and in-flight results together.
    pending: VecDeque<Pending>,
    tx: Option<mpsc::Sender<Job>>,
    failed: bool,
}

impl VoiceTurn {
    pub fn is_drained(&self) -> bool {
        self.pending.is_empty()
    }

    pub fn cancel(&mut self) {
        self.failed = true;
        self.pending.clear();
        self.tx = None;
    }

    pub fn submit(&mut self, stage: &VoiceStage, pcm: Vec<i16>) -> Result<(), VoiceError> {
        self.enqueue(stage, Some(pcm))
    }

    pub fn finish(&mut self, stage: &VoiceStage) -> Result<(), VoiceError> {
        self.enqueue(stage, None)
    }

    fn enqueue(&mut self, stage: &VoiceStage, pcm: Option<Vec<i16>>) -> Result<(), VoiceError> {
        let result = self.try_enqueue(stage, pcm);
        if result.is_err() {
            self.cancel();
        }
        result
    }

    fn try_enqueue(&mut self, stage: &VoiceStage, pcm: Option<Vec<i16>>) -> Result<(), VoiceError> {
        let now = Instant::now();
        let last = pcm.is_none();
        if self.failed
            || self.pending.back().is_some_and(|p| p.last)
            || self.pending.front().is_some_and(|p| now >= p.deadline)
            || pcm.as_ref().is_some_and(|v| {
                v.len() > stage.limits.samples || self.pending.len() >= stage.limits.blocks
            })
        {
            return Err(VoiceError);
        }
        if pcm.as_ref().is_some_and(Vec::is_empty) || (last && self.tx.is_none()) {
            return Ok(());
        }
        let deadline = now.checked_add(stage.limits.timeout).ok_or(VoiceError)?;
        if self.tx.is_none() {
            self.tx = Some(stage.spawn()?);
        }
        let (reply, rx) = oneshot::channel();
        self.tx
            .as_ref()
            .ok_or(VoiceError)?
            .try_send(Job {
                pcm,
                deadline,
                reply,
            })
            .map_err(|_| VoiceError)?;
        self.pending.push_back(Pending {
            deadline,
            reply: rx,
            last,
        });
        Ok(())
    }

    pub fn poll(&mut self, now: Instant) -> Result<Option<(Vec<i16>, bool)>, VoiceError> {
        if self.failed {
            return Err(VoiceError);
        }
        let Some(front) = self.pending.front_mut() else {
            return Ok(None);
        };
        if now < front.deadline {
            match front.reply.try_recv() {
                Ok(pcm) => {
                    let last = front.last;
                    self.pending.pop_front();
                    return Ok(Some((pcm, last)));
                }
                Err(oneshot::error::TryRecvError::Empty) => return Ok(None),
                Err(oneshot::error::TryRecvError::Closed) => {}
            }
        }
        self.cancel();
        Err(VoiceError)
    }
}

#[cfg(test)]
mod tests;
