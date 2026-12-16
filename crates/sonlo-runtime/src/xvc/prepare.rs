use super::{
    features_payload, resolve_and_verify, validate_model, Frame, FrameKind as K,
    RuntimeCompatibility, SetupError, VoiceSource, VoiceWorkerTransport, WorkerFault,
    WorkerSupervisor,
};
use crate::voice_stage::{StepTier, VoiceStage};
use serde_json::{json, Value};
use std::{path::Path, time::Duration};
use tokio::{
    sync::watch,
    time::{timeout_at, Instant},
};

const DEADLINE: Duration = Duration::from_secs(30);
#[derive(Debug, thiserror::Error)]
pub enum PreparationError {
    #[error("voice preparation timed out")]
    Timeout,
    #[error("voice preparation cancelled")]
    Cancelled,
    #[error(transparent)]
    Setup(#[from] SetupError),
    #[error(transparent)]
    Worker(#[from] WorkerFault),
}

#[derive(Default, Clone)]
pub struct Cancellation(watch::Sender<bool>);
impl Cancellation {
    pub fn cancel(&self) {
        self.0.send_replace(true);
    }
    async fn cancelled(&self) {
        let _ = self.0.subscribe().wait_for(|v| *v).await;
    }
}

pub struct WarmupMetrics {
    pub steps: u64,
    pub elapsed: Duration,
    pub pid: u32,
    pub env_keys: Vec<String>,
}
pub struct Warmup {
    tier: StepTier,
    fast: u8,
}
impl Warmup {
    pub fn new(tier: StepTier) -> Self {
        Self { tier, fast: 0 }
    }
    pub fn observe(&mut self, step: Duration, total: Duration) -> Result<bool, PreparationError> {
        if total >= DEADLINE {
            return Err(PreparationError::Timeout);
        }
        self.fast = if step < self.tier.duration() {
            self.fast.saturating_add(1)
        } else {
            0
        };
        Ok(self.fast >= 3)
    }
}

async fn exchange(
    worker: &mut WorkerSupervisor,
    kind: K,
    seq: u64,
    payload: Vec<u8>,
) -> Result<Value, WorkerFault> {
    let request = Frame {
        payload,
        ..Frame::new(kind, 0, seq)
    };
    worker.transport.send(&request).await?;
    let reply = worker.transport.recv().await?;
    request.check_reply(&reply)?;
    if kind == K::WarmupStep && reply.kind == K::StepDone {
        return Ok(Value::Null);
    }
    if reply.kind != K::Ready || kind == K::WarmupStep {
        return Err(WorkerFault::Protocol);
    }
    serde_json::from_slice(&reply.payload).map_err(|_| WorkerFault::Protocol)
}

async fn initialize(
    worker: &mut WorkerSupervisor,
    start: Instant,
    model: Value,
    tier: StepTier,
    source: VoiceSource,
) -> Result<WarmupMetrics, PreparationError> {
    let hello = exchange(worker, K::Hello, 1, br#"{"protocol_version":1}"#.to_vec()).await?;
    if hello["protocol_version"] != 1
        || hello["model_id"] != "xvc"
        || !hello["capabilities"]
            .as_array()
            .is_some_and(|a| a.contains(&json!("streaming_vc")))
    {
        return Err(WorkerFault::Protocol.into());
    }
    let env_keys = serde_json::from_value(hello["env_keys"].clone()).unwrap_or_default();
    let loaded = exchange(worker, K::LoadModel, 2, model.to_string().into_bytes()).await?;
    validate_model(&loaded, tier)?;
    let profile = exchange(worker, K::LoadFeatures, 3, features_payload(1, source)?).await?;
    if profile["profile_version"] != 1 {
        return Err(WorkerFault::Protocol.into());
    }
    let mut warmup = Warmup::new(tier);
    let mut steps = 0;
    loop {
        steps += 1;
        let now = Instant::now();
        exchange(worker, K::WarmupStep, steps + 3, vec![0; 11520]).await?;
        if warmup.observe(now.elapsed(), start.elapsed())? {
            return Ok(WarmupMetrics {
                steps,
                elapsed: start.elapsed(),
                pid: worker.pid(),
                env_keys,
            });
        }
    }
}

pub async fn prepare_voice(
    dir: Option<&Path>,
    tier: StepTier,
    source: VoiceSource,
    args: &[String],
    cancel: &Cancellation,
) -> Result<(VoiceStage, WarmupMetrics), PreparationError> {
    let start = Instant::now();
    let deadline = start + DEADLINE;
    let dir = dir.map(Path::to_owned);
    let runtime = tokio::select! {
        biased;
        ()=cancel.cancelled()=>return Err(PreparationError::Cancelled),
        verified=timeout_at(deadline,tokio::task::spawn_blocking(move||resolve_and_verify(dir.as_deref())))=>verified.map_err(|_|PreparationError::Timeout)?.map_err(|_|SetupError::Manifest)??,
    };
    let model = json!({"model_root":runtime.root().to_str().ok_or(SetupError::Path)?,"model_version":RuntimeCompatibility::MODEL_VERSION,"step_ms":tier.ms(),"sample_rate":24000});
    if start.elapsed() >= DEADLINE {
        return Err(PreparationError::Timeout);
    }
    let mut worker = WorkerSupervisor::spawn(&runtime, args)?;
    let result = tokio::select! {
        biased;
        ()=cancel.cancelled()=>Err(PreparationError::Cancelled),
        result=timeout_at(deadline,initialize(&mut worker,start,model,tier,source))=>result.unwrap_or(Err(PreparationError::Timeout)),
    };
    match result {
        Ok(metrics) => Ok((VoiceStage::from_worker(worker, tier), metrics)),
        Err(e) => {
            worker.terminate().await;
            Err(e)
        }
    }
}
