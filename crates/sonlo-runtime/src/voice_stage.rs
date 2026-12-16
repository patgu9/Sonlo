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

struct ProcessorStage {
    factory: Arc<dyn Fn() -> Result<Box<dyn VoiceProcessor>, VoiceError> + Send + Sync>,
    limits: VoiceLimits,
    permits: Arc<Semaphore>,
}

impl ProcessorStage {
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

impl ProcessorStage {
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
        let result = stage
            .processor
            .as_ref()
            .ok_or(VoiceError)
            .and_then(|p| self.try_enqueue(p, pcm));
        if result.is_err() {
            self.cancel();
        }
        result
    }

    fn try_enqueue(
        &mut self,
        stage: &ProcessorStage,
        pcm: Option<Vec<i16>>,
    ) -> Result<(), VoiceError> {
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

mod limits;
mod scheduler;
mod turn;
use crate::xvc::{VoiceWorkerTransport, WorkerFault, WorkerSupervisor};
pub use limits::*;
pub use scheduler::TurnScheduler;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Mutex, MutexGuard,
};
use tokio::{sync::Notify, task::JoinHandle};

pub enum VoiceStageEvent {
    Audio(u64, Vec<i16>),
    Drained(u64),
    TurnFaulted(u64, TurnFault),
    WorkerFailed(WorkerFault),
}

struct Shared {
    scheduler: Mutex<TurnScheduler>,
    wake: Notify,
    events: Notify,
    epoch: AtomicU64,
}
impl Shared {
    fn lock(&self) -> MutexGuard<'_, TurnScheduler> {
        self.scheduler
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    async fn run<T: VoiceWorkerTransport>(
        &self,
        worker: &mut WorkerSupervisor<T>,
    ) -> Result<(), WorkerFault> {
        while self.epoch.load(Ordering::Acquire) == 1 {
            let (action, deadline) = {
                let mut s = self.lock();
                let now = Instant::now();
                s.expire(now)?;
                let frame = s.dispatch(now);
                (frame, s.deadline())
            };
            self.events.notify_one();
            if let Some(frame) = action {
                tokio::time::timeout_at(
                    deadline.expect("in flight").into(),
                    worker.transport.send(&frame),
                )
                .await
                .map_err(|_| WorkerFault::Unresponsive)??;
            }
            tokio::select! {
                () = self.wake.notified() => {},
                () = async {
                    match deadline {
                        Some(d) => tokio::time::sleep_until(d.into()).await,
                        None => std::future::pending().await,
                    }
                } => {},
                result = worker.transport.recv() => {
                    let reply = result?;
                    let mut s = self.lock();
                    if self.epoch.load(Ordering::Acquire) == 1 {
                        s.reply(&reply, Instant::now())?;
                    }
                }
            }
        }
        // Only TeardownHandle may start shutdown after the actor flushes playback.
        std::future::pending().await
    }
}

pub(crate) struct VoiceReservation {
    id: u64,
    state: Arc<Shared>,
}
impl Drop for VoiceReservation {
    fn drop(&mut self) {
        self.state.lock().cancel_turn(self.id, Instant::now());
        self.state.wake.notify_one();
    }
}

#[derive(Clone)]
pub struct VoiceTelemetry(Arc<Shared>);
impl VoiceTelemetry {
    pub fn step_times(&self) -> Vec<Duration> {
        self.0.lock().timings.iter().copied().collect()
    }
}

pub struct TeardownHandle {
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}
impl TeardownHandle {
    pub async fn shutdown(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

pub struct VoiceStage {
    processor: Option<ProcessorStage>,
    stream: Option<Arc<Shared>>,
    teardown: Option<TeardownHandle>,
}
impl VoiceStage {
    pub fn new(
        factory: impl Fn() -> Result<Box<dyn VoiceProcessor>, VoiceError> + Send + Sync + 'static,
        limits: VoiceLimits,
    ) -> Self {
        Self {
            processor: Some(ProcessorStage::new(factory, limits)),
            stream: None,
            teardown: None,
        }
    }
    pub fn from_worker<T: VoiceWorkerTransport>(
        mut worker: WorkerSupervisor<T>,
        tier: StepTier,
    ) -> Self {
        let stream = Arc::new(Shared {
            scheduler: Mutex::new(TurnScheduler::new(tier)),
            wake: Notify::new(),
            events: Notify::new(),
            epoch: AtomicU64::new(1),
        });
        let state = stream.clone();
        let (stop, rx) = oneshot::channel();
        let task = tokio::spawn(async move {
            let result = tokio::select! {
                biased;
                _=rx=>Ok(()),
                result=state.run(&mut worker)=>result,
            };
            if let Err(reason) = result {
                state.lock().fail(reason);
                state.events.notify_one();
                worker.terminate().await;
            } else {
                worker.shutdown().await;
            }
        });
        Self {
            processor: None,
            stream: Some(stream),
            teardown: Some(TeardownHandle {
                stop: Some(stop),
                task: Some(task),
            }),
        }
    }
    pub fn telemetry(&self) -> Option<VoiceTelemetry> {
        self.stream.clone().map(VoiceTelemetry)
    }
    pub(crate) fn streaming(&self) -> bool {
        self.stream.is_some()
    }
    pub(crate) fn reserve(&self, id: u64) -> Option<VoiceReservation> {
        let state = self.stream.as_ref()?;
        self.submit(id, Vec::new()).ok()?;
        Some(VoiceReservation {
            id,
            state: state.clone(),
        })
    }
    pub fn submit(&self, id: u64, pcm: Vec<i16>) -> Result<(), TurnFault> {
        let state = self.stream.as_ref().ok_or(TurnFault::Closed)?;
        let result = state.lock().submit(id, pcm, Instant::now());
        state.wake.notify_one();
        state.events.notify_one();
        result
    }
    pub fn finish(&self, id: u64) {
        if let Some(s) = &self.stream {
            s.lock().finish(id);
            s.wake.notify_one();
            s.events.notify_one();
        }
    }
    pub fn cancel_turn(&self, id: u64) {
        if let Some(s) = &self.stream {
            s.lock().cancel_turn(id, Instant::now());
            s.wake.notify_one();
        }
    }
    pub async fn recv_event(&self) -> VoiceStageEvent {
        let Some(s) = &self.stream else {
            return std::future::pending().await;
        };
        loop {
            if let Some(event) = s.lock().events.pop_front() {
                s.wake.notify_one();
                return event;
            }
            s.events.notified().await;
        }
    }
    pub fn invalidate_all_sync(&mut self) -> TeardownHandle {
        if let Some(state) = &self.stream {
            state.epoch.fetch_add(1, Ordering::AcqRel);
            let mut s = state.lock();
            s.fail(WorkerFault::Exited);
            s.events.clear();
        }
        self.teardown.take().unwrap_or(TeardownHandle {
            stop: None,
            task: None,
        })
    }
}
