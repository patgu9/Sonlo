use super::{
    decode_features_payload, encode_extract_payload, feature_bytes_payload, ExtractedFeatures,
};
use super::{
    features_payload, resolve_and_verify, validate_model, Frame, FrameKind as K,
    RuntimeCompatibility, SetupError, VoiceSource, VoiceWorkerTransport, WorkerFault,
    WorkerSupervisor,
};
use crate::profile::{model_revision_hash, ProfileError, ProfileStore, RecordingQcRejection};
use crate::voice_stage::{StepTier, VoiceStage};
use serde_json::{json, Value};
use std::{path::Path, time::Duration};
use tokio::{
    sync::watch,
    time::{timeout_at, Instant},
};
use zeroize::Zeroize;

const DEADLINE: Duration = Duration::from_secs(30);
#[derive(Debug, thiserror::Error)]
pub enum PreparationError {
    #[error(transparent)]
    Profile(#[from] ProfileError),
    #[error(transparent)]
    Quality(#[from] RecordingQcRejection),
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
    pub fn is_cancelled(&self) -> bool {
        *self.0.borrow()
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
    worker: &mut impl VoiceWorkerTransport,
    kind: K,
    seq: u64,
    payload: Vec<u8>,
) -> Result<Value, WorkerFault> {
    let mut request = Frame {
        payload,
        ..Frame::new(kind, 0, seq)
    };
    let sent = worker.send(&request).await;
    if kind == K::LoadFeatures {
        request.payload.zeroize();
    }
    sent?;
    let reply = worker.recv().await?;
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
    let env_keys = load_model(&mut worker.transport, model, tier).await?;
    load_features(&mut worker.transport, source).await?;
    let mut warmup = Warmup::new(tier);
    let mut steps = 0;
    loop {
        steps += 1;
        let now = Instant::now();
        exchange(
            &mut worker.transport,
            K::WarmupStep,
            steps + 3,
            vec![0; 11520],
        )
        .await?;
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
    let model = model_config(runtime.root(), tier)?;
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

fn model_config(root: &Path, tier: StepTier) -> Result<Value, SetupError> {
    Ok(
        json!({"model_root":root.to_str().ok_or(SetupError::Path)?,"model_version":RuntimeCompatibility::MODEL_VERSION,"step_ms":tier.ms(),"sample_rate":24000}),
    )
}

async fn load_model(
    worker: &mut impl VoiceWorkerTransport,
    model: Value,
    tier: StepTier,
) -> Result<Vec<String>, PreparationError> {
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
    Ok(env_keys)
}

async fn load_features(
    worker: &mut impl VoiceWorkerTransport,
    source: VoiceSource,
) -> Result<(), PreparationError> {
    let payload = match source {
        VoiceSource::EncryptedProfile {
            profile_ref,
            profile_key,
            profile_store_root,
        } => {
            let profile = tokio::task::spawn_blocking(move || {
                ProfileStore::new(profile_store_root).load(
                    &profile_ref,
                    &model_revision_hash(RuntimeCompatibility::MODEL_VERSION),
                    &profile_key,
                )
            })
            .await
            .map_err(|_| WorkerFault::Exited)??;
            feature_bytes_payload(profile_ref.format_version, "features", &profile.features)?
        }
        other => features_payload(1, other)?,
    };
    let profile = exchange(worker, K::LoadFeatures, 3, payload).await?;
    if profile["profile_version"] != 1 {
        return Err(WorkerFault::Protocol.into());
    }
    Ok(())
}

pub const MIN_SPEAKER_CONSISTENCY: f32 = 0.75;

pub async fn extract_features_with_transport(
    worker: &mut impl VoiceWorkerTransport,
    root: &Path,
    tier: StepTier,
    pcm: &[i16],
) -> Result<ExtractedFeatures, PreparationError> {
    let mut request = Frame {
        payload: encode_extract_payload(24000, pcm)?,
        real_samples: pcm.len() as u32,
        ..Frame::new(K::Extract, 0, 3)
    };
    load_model(worker, model_config(root, tier)?, tier).await?;
    worker.send(&request).await?;
    request.payload.zeroize();
    let mut reply = worker.recv().await?;
    request.check_reply(&reply)?;
    if reply.kind != K::Features {
        return Err(WorkerFault::Protocol.into());
    }
    let result = decode_features_payload(&reply.payload);
    reply.payload.zeroize();
    let features = result?;
    if features.speaker_consistency < MIN_SPEAKER_CONSISTENCY {
        return Err(RecordingQcRejection::OverlappingSpeakers.into());
    }
    Ok(features)
}

pub async fn render_preview_with_transport(
    worker: &mut impl VoiceWorkerTransport,
    root: &Path,
    tier: StepTier,
    source: VoiceSource,
    pcm: &[i16],
) -> Result<Vec<i16>, PreparationError> {
    load_model(worker, model_config(root, tier)?, tier).await?;
    load_features(worker, source).await?;
    let begin = Frame::new(K::BeginTurn, 1, 4);
    worker.send(&begin).await?;
    let ready = worker.recv().await?;
    begin.check_reply(&ready)?;
    if ready.kind != K::Ready {
        return Err(WorkerFault::Protocol.into());
    }
    let mut output = Vec::with_capacity(pcm.len());
    let mut sent = 0;
    let mut seq = 5;
    loop {
        let window = if sent == 0 {
            crate::voice_stage::FIRST_WINDOW_SAMPLES_24K
        } else {
            tier.samples()
        };
        let count = window.min(pcm.len() - sent);
        let drain = count < window;
        let kind = if drain { K::Drain } else { K::Step };
        let mut request = Frame::new(kind, 1, seq);
        if sent == 0 && !drain {
            request.flags = super::FIRST_WINDOW;
        }
        request.real_samples = count as u32;
        request.payload = pcm[sent..sent + count]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        sent += count;
        worker.send(&request).await?;
        loop {
            let reply = worker.recv().await?;
            request.check_reply(&reply)?;
            match reply.kind {
                K::Audio => {
                    let n = reply.real_samples as usize;
                    if n == 0 || reply.payload.len() != n * 2 {
                        return Err(WorkerFault::Protocol.into());
                    }
                    if n > sent - output.len() {
                        return Err(WorkerFault::SampleCountMismatch.into());
                    }
                    output.extend(
                        reply
                            .payload
                            .chunks_exact(2)
                            .map(|s| i16::from_le_bytes([s[0], s[1]])),
                    );
                }
                K::StepDone if !drain => break,
                K::Drained if drain => {
                    if output.len() != pcm.len() {
                        return Err(WorkerFault::SampleCountMismatch.into());
                    }
                    return Ok(output);
                }
                _ => return Err(WorkerFault::Protocol.into()),
            }
        }
        seq += 1;
    }
}
