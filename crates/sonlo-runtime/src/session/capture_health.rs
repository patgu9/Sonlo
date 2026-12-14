use std::sync::mpsc;
use std::time::Duration;

use sonlo_audio::capture::{
    AecConfig, CaptureControl, CaptureProgress, CaptureRuntimeStats, CaptureTelemetry,
    PhysicalMicCapture,
};
use sonlo_core::types::DeviceManifest;
use tokio::sync::oneshot;

use super::RuntimeError;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum CaptureFault {
    NoFirstFrame,
    Stalled,
    Render,
}

impl CaptureFault {
    pub fn reason(&self) -> &'static str {
        match self {
            Self::NoFirstFrame => "麦克风未收到首帧，请松开后重试",
            Self::Stalled => "麦克风采集中断，请松开后重试",
            Self::Render => "麦克风连续读取失败，请松开后重试",
        }
    }
}

#[derive(Default)]
pub(super) struct CaptureWatch {
    since: Option<Duration>,
    sequence: u64,
    received: bool,
}

impl CaptureWatch {
    pub fn arm(&mut self, now: Duration, progress: CaptureProgress) {
        self.since = Some(now);
        self.sequence = progress.sequence;
        self.received = false;
    }

    pub fn poll(&mut self, now: Duration, progress: CaptureProgress) -> Option<CaptureFault> {
        let since = self.since?;
        if self.sequence != progress.sequence {
            self.received = true;
            self.since = Some(now);
            self.sequence = progress.sequence;
            return None;
        }
        let limit = if self.received { 1000 } else { 1500 };
        if now.saturating_sub(since) < Duration::from_millis(limit) {
            return None;
        }
        self.since = None;
        Some(if progress.consecutive_errors >= 3 {
            CaptureFault::Render
        } else if self.received {
            CaptureFault::Stalled
        } else {
            CaptureFault::NoFirstFrame
        })
    }
}

#[cfg(target_os = "macos")]
use sonlo_audio::capture::CaptureObservation;
#[cfg(target_os = "macos")]
use sonlo_core::SonloError;

pub(super) struct Opened {
    #[cfg(target_os = "macos")]
    pub format: Option<CaptureObservation>,
    pub control: CaptureControl,
    pub telemetry: CaptureTelemetry,
    pub consumer: ringbuf::HeapCons<f32>,
}

impl Opened {
    fn new(capture: &PhysicalMicCapture, consumer: ringbuf::HeapCons<f32>) -> Self {
        Self {
            #[cfg(target_os = "macos")]
            format: Some(capture.current_format()),
            control: capture.control(),
            telemetry: capture.telemetry().clone(),
            consumer,
        }
    }
}

pub(super) type Reply = oneshot::Sender<Option<Opened>>;

enum Request {
    Recover(Reply),
    #[cfg(target_os = "macos")]
    Observe(mpsc::Sender<Result<CaptureObservation, SonloError>>),
    #[cfg(target_os = "macos")]
    Reopen(CaptureObservation, mpsc::Sender<Result<Opened, SonloError>>),
}

pub(super) struct Owner {
    commands: Option<mpsc::Sender<Request>>,
    #[cfg(test)]
    requests: Option<mpsc::Sender<Reply>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

#[cfg(test)]
impl Owner {
    pub fn new(requests: mpsc::Sender<Reply>, worker: Option<std::thread::JoinHandle<()>>) -> Self {
        Self {
            commands: None,
            requests: Some(requests),
            worker,
        }
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        // The worker waits on this channel and only sends nonblocking replies.
        drop(self.commands.take());
        #[cfg(test)]
        drop(self.requests.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub(super) async fn start(
    uid: String,
    follow_default: bool,
    manifest: DeviceManifest,
    aec: AecConfig,
) -> Result<(Opened, Owner), RuntimeError> {
    let (requests, inbox) = mpsc::channel::<Request>();
    let (tx, rx) = oneshot::channel();
    let worker = std::thread::Builder::new()
        .name("sonlo-capture".into())
        .spawn(move || {
            let (first, consumer) =
                match PhysicalMicCapture::start_uid(&uid, follow_default, &manifest, aec) {
                    Ok(pair) => pair,
                    Err(error) => {
                        let _ = tx.send(Err(error));
                        return;
                    }
                };
            let binding = first.binding().clone();
            if tx.send(Ok(Opened::new(&first, consumer))).is_err() {
                return;
            }
            let mut stream = Some(first);
            for request in inbox {
                let reply = match request {
                    Request::Recover(reply) => reply,
                    #[cfg(target_os = "macos")]
                    Request::Observe(reply) => {
                        let result = stream
                            .as_ref()
                            .ok_or(SonloError::Audio("missing stream".into()))
                            .and_then(PhysicalMicCapture::observe_format);
                        let _ = reply.send(result);
                        continue;
                    }
                    #[cfg(target_os = "macos")]
                    Request::Reopen(expected, reply) => {
                        let result = stream
                            .take()
                            .ok_or(SonloError::Audio("missing stream".into()))
                            .and_then(|cap| cap.reopen_muted(expected))
                            .map(|(cap, consumer)| {
                                let opened = Opened::new(&cap, consumer);
                                stream = Some(cap);
                                opened
                            });
                        let _ = reply.send(result);
                        continue;
                    }
                };
                drop(stream.take());
                if reply.is_closed() {
                    continue;
                }
                if let Ok((capture, consumer)) =
                    PhysicalMicCapture::reopen_same(&binding, &manifest)
                {
                    if reply.send(Some(Opened::new(&capture, consumer))).is_ok() {
                        stream = Some(capture);
                    }
                } else {
                    let _ = reply.send(None);
                }
            }
        })?;
    let owner = Owner {
        commands: Some(requests),
        #[cfg(test)]
        requests: None,
        worker: Some(worker),
    };
    let initial = rx
        .await
        .map_err(|_| RuntimeError::Audio("Microphone worker stopped".into()))??;
    Ok((initial, owner))
}

#[derive(Default)]
pub(super) struct Recovery {
    generation: u64,
    pending: Option<(u64, bool)>,
    missing: bool,
    pub wants_speech: bool,
    pub held: bool,
}

impl Recovery {
    fn request(&mut self, manual: bool) -> Option<u64> {
        if self.pending.is_some() {
            return None;
        }
        self.generation += 1;
        self.pending = Some((self.generation, manual));
        Some(self.generation)
    }

    pub fn fault(&mut self) -> Option<u64> {
        self.held = true;
        self.missing = true;
        self.request(false)
    }

    pub fn press(&mut self) -> Option<u64> {
        if self.held || !self.missing {
            return None;
        }
        self.held = true;
        self.wants_speech = true;
        self.request(true)
    }

    pub fn release(&mut self) {
        self.held = false;
        self.wants_speech = false;
        if self.manual() {
            self.pending = None;
        }
    }

    pub fn manual(&self) -> bool {
        matches!(self.pending, Some((_, true)))
    }

    pub fn invalidate(&mut self) {
        self.pending = None;
        self.release();
    }

    pub fn complete(&mut self, id: u64, ok: bool) -> Option<bool> {
        let (current, _) = self.pending?;
        if id != current {
            return None;
        }
        self.pending = None;
        self.missing = !ok;
        let start = ok && self.wants_speech && self.held;
        self.wants_speech = false;
        if start {
            self.held = false;
        }
        Some(start)
    }
}

pub(super) struct Microphone {
    #[cfg(target_os = "macos")]
    pub format: Option<CaptureObservation>,
    pub control: CaptureControl,
    pub telemetry: CaptureTelemetry,
    pub watch: CaptureWatch,
    pub waiting: bool,
    pub recovery: Recovery,
    previous: CaptureRuntimeStats,
    owner: Owner,
    reply: Option<(u64, oneshot::Receiver<Option<Opened>>)>,
}

impl Drop for Microphone {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Microphone {
    pub fn new(control: CaptureControl, telemetry: CaptureTelemetry, owner: Owner) -> Self {
        Self {
            #[cfg(target_os = "macos")]
            format: None,
            control,
            telemetry,
            owner,
            watch: CaptureWatch::default(),
            waiting: false,
            recovery: Recovery::default(),
            previous: CaptureRuntimeStats::default(),
            reply: None,
        }
    }

    pub fn stats(&self) -> CaptureRuntimeStats {
        let stats = self.control.stats();
        CaptureRuntimeStats {
            input_callbacks: self.previous.input_callbacks + stats.input_callbacks,
            render_errors: self.previous.render_errors + stats.render_errors,
            dropped_frames: self.previous.dropped_frames + stats.dropped_frames,
        }
    }

    pub fn set_capture_active(&self, active: bool) {
        self.control.set_capture_active(active);
    }

    pub fn begin_press(&mut self, now: Duration, consumer: &mut ringbuf::HeapCons<f32>) {
        self.watch.arm(now, CaptureProgress::default());
        self.try_open_gate(consumer);
    }

    pub fn try_open_gate(&mut self, consumer: &mut ringbuf::HeapCons<f32>) {
        self.waiting = match self.control.try_begin_press(consumer) {
            Some(progress) => {
                self.watch.sequence = progress.sequence;
                false
            }
            None => true,
        };
    }

    pub fn cancel(&mut self) {
        self.waiting = false;
        self.set_capture_active(false);
        self.watch = CaptureWatch::default();
        self.recovery.invalidate();
        self.reply = None;
    }

    pub fn release(&mut self) {
        if self.recovery.manual() {
            self.reply = None;
        }
        self.recovery.release();
    }

    fn request(&mut self, id: u64) {
        let (tx, rx) = oneshot::channel();
        if let Some(commands) = &self.owner.commands {
            let _ = commands.send(Request::Recover(tx));
            self.reply = Some((id, rx));
            return;
        }
        #[cfg(test)]
        if let Some(requests) = &self.owner.requests {
            let _ = requests.send(tx);
        }
        self.reply = Some((id, rx));
    }

    pub fn fault(&mut self) {
        if let Some(id) = self.recovery.fault() {
            self.request(id);
        }
    }

    pub fn can_start(&mut self) -> bool {
        if !self.recovery.missing {
            return !self.recovery.held;
        }
        if let Some(id) = self.recovery.press() {
            self.request(id);
        }
        false
    }

    pub fn poll_open(&mut self) -> Option<Result<(ringbuf::HeapCons<f32>, bool), ()>> {
        let (id, rx) = self.reply.as_mut()?;
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(oneshot::error::TryRecvError::Empty) => return None,
            Err(oneshot::error::TryRecvError::Closed) => None,
        };
        let start = self.recovery.complete(*id, result.is_some())?;
        self.reply = None;
        let Some(opened) = result else {
            return Some(Err(()));
        };
        Some(Ok((self.replace(opened), start)))
    }

    fn replace(&mut self, opened: Opened) -> ringbuf::HeapCons<f32> {
        self.previous = self.stats();
        #[cfg(target_os = "macos")]
        {
            self.format = opened.format;
        }
        self.control = opened.control;
        self.telemetry = opened.telemetry;
        opened.consumer
    }

    #[cfg(target_os = "macos")]
    fn query<T>(
        &self,
        request: impl FnOnce(mpsc::Sender<Result<T, SonloError>>) -> Request,
    ) -> Result<T, SonloError> {
        let stopped = || SonloError::Audio("capture worker unavailable".into());
        let (tx, rx) = mpsc::channel();
        self.owner
            .commands
            .as_ref()
            .ok_or_else(stopped)?
            .send(request(tx))
            .map_err(|_| stopped())?;
        rx.recv_timeout(Duration::from_secs(2))
            .map_err(|_| stopped())?
    }

    #[cfg(target_os = "macos")]
    pub fn observe(&self) -> Result<Option<CaptureObservation>, SonloError> {
        if self.recovery.missing || self.format.is_none() {
            return Ok(self.format);
        }
        self.query(Request::Observe).map(Some)
    }

    #[cfg(target_os = "macos")]
    pub fn reopen(
        &mut self,
        expected: CaptureObservation,
    ) -> Result<ringbuf::HeapCons<f32>, SonloError> {
        let opened = self.query(|reply| Request::Reopen(expected, reply))?;
        Ok(self.replace(opened))
    }
}
