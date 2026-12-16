use super::XVC_PROTOCOL_VERSION;
use crate::voice_stage::StepTier;
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncReadExt};

pub const FIRST_WINDOW: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum WorkerFault {
    #[error("invalid voice worker frame")]
    Protocol,
    #[error("voice worker exited")]
    Exited,
    #[error("voice worker unresponsive")]
    Unresponsive,
    #[error("converted sample count mismatch")]
    SampleCountMismatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum FrameKind {
    Hello = 1,
    LoadModel = 2,
    LoadFeatures = 3,
    WarmupStep = 4,
    BeginTurn = 5,
    Step = 6,
    Drain = 7,
    CancelTurn = 8,
    Shutdown = 9,
    Extract = 10,
    Ready = 101,
    Audio = 102,
    StepDone = 103,
    Drained = 104,
    Cancelled = 105,
    Features = 106,
    Error = 127,
}
impl FrameKind {
    fn decode(value: u16) -> Result<Self, WorkerFault> {
        [
            Self::Hello,
            Self::LoadModel,
            Self::LoadFeatures,
            Self::WarmupStep,
            Self::BeginTurn,
            Self::Step,
            Self::Drain,
            Self::CancelTurn,
            Self::Shutdown,
            Self::Extract,
            Self::Ready,
            Self::Audio,
            Self::StepDone,
            Self::Drained,
            Self::Cancelled,
            Self::Features,
            Self::Error,
        ]
        .into_iter()
        .find(|k| *k as u16 == value)
        .ok_or(WorkerFault::Protocol)
    }
    fn validate(self, n: usize) -> Result<(), WorkerFault> {
        let ok = match self {
            Self::WarmupStep | Self::Step | Self::Drain | Self::Audio | Self::Drained => {
                n <= 65536 && n % 2 == 0
            }
            Self::LoadFeatures | Self::Features => n <= 4 * 1024 * 1024,
            Self::Extract => n <= 16 * 1024 * 1024,
            _ => n <= 4096,
        };
        ok.then_some(()).ok_or(WorkerFault::Protocol)
    }
}

#[derive(PartialEq, Eq)]
pub struct Frame {
    pub kind: FrameKind,
    pub worker_epoch: u64,
    pub session_epoch: u64,
    pub turn_gen: u64,
    pub seq: u64,
    pub real_samples: u32,
    pub flags: u32,
    pub payload: Vec<u8>,
}
impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Frame")
            .field("kind", &self.kind)
            .field("seq", &self.seq)
            .finish_non_exhaustive()
    }
}

impl Frame {
    pub fn new(kind: FrameKind, turn_gen: u64, seq: u64) -> Self {
        Self {
            kind,
            worker_epoch: 1,
            session_epoch: 1,
            turn_gen,
            seq,
            real_samples: 0,
            flags: 0,
            payload: Vec::new(),
        }
    }
    #[must_use]
    pub fn reply(&self, kind: FrameKind) -> Self {
        Self {
            worker_epoch: self.worker_epoch,
            session_epoch: self.session_epoch,
            ..Self::new(kind, self.turn_gen, self.seq)
        }
    }
    pub fn check_reply(&self, reply: &Self) -> Result<(), WorkerFault> {
        if (
            self.worker_epoch,
            self.session_epoch,
            self.turn_gen,
            self.seq,
        ) != (
            reply.worker_epoch,
            reply.session_epoch,
            reply.turn_gen,
            reply.seq,
        ) {
            return Err(WorkerFault::Protocol);
        }
        Ok(())
    }
    pub fn encode(&self) -> Result<Vec<u8>, WorkerFault> {
        self.kind.validate(self.payload.len())?;
        let mut data = Vec::with_capacity(52 + self.payload.len());
        data.extend(b"SXVC");
        data.extend(XVC_PROTOCOL_VERSION.to_le_bytes());
        data.extend((self.kind as u16).to_le_bytes());
        data.extend((self.payload.len() as u32).to_le_bytes());
        for value in [
            self.worker_epoch,
            self.session_epoch,
            self.turn_gen,
            self.seq,
        ] {
            data.extend(value.to_le_bytes());
        }
        data.extend(self.real_samples.to_le_bytes());
        data.extend(self.flags.to_le_bytes());
        data.extend(&self.payload);
        Ok(data)
    }
}
pub struct FrameCodec;
impl FrameCodec {
    pub async fn read(input: &mut (impl AsyncRead + Unpin)) -> Result<Frame, WorkerFault> {
        let mut header = [0; 52];
        input
            .read_exact(&mut header)
            .await
            .map_err(|_| WorkerFault::Exited)?;
        if &header[..4] != b"SXVC"
            || u16::from_le_bytes([header[4], header[5]]) != XVC_PROTOCOL_VERSION
        {
            return Err(WorkerFault::Protocol);
        }
        let kind = FrameKind::decode(u16::from_le_bytes([header[6], header[7]]))?;
        let word = |i| u32::from_le_bytes(header[i..i + 4].try_into().expect("fixed header"));
        let long = |i| u64::from_le_bytes(header[i..i + 8].try_into().expect("fixed header"));
        let n = word(8) as usize;
        kind.validate(n)?;
        let mut payload = vec![0; n];
        input
            .read_exact(&mut payload)
            .await
            .map_err(|_| WorkerFault::Exited)?;
        Ok(Frame {
            kind,
            worker_epoch: long(12),
            session_epoch: long(20),
            turn_gen: long(28),
            seq: long(36),
            real_samples: word(44),
            flags: word(48),
            payload,
        })
    }
}

pub type VoiceSource = VoiceStageSource;
pub enum VoiceStageSource {
    ReferencePcm24k(Vec<i16>),
    EncryptedProfile {
        profile_ref: crate::profile::ProfileRef,
        profile_key: crate::profile::ProfileKey,
        profile_store_root: std::path::PathBuf,
    },
    Reference(Vec<i16>),
    Features(Vec<u8>),
}
pub fn features_payload(version: u16, source: VoiceSource) -> Result<Vec<u8>, WorkerFault> {
    let (name, bytes) = match source {
        VoiceSource::EncryptedProfile { .. } => return Err(WorkerFault::Protocol),
        VoiceSource::ReferencePcm24k(pcm) | VoiceSource::Reference(pcm) => (
            "reference_pcm24k",
            pcm.into_iter().flat_map(i16::to_le_bytes).collect(),
        ),
        VoiceSource::Features(bytes) => ("features", bytes),
    };
    feature_bytes_payload(version, name, &bytes)
}
pub(super) fn feature_bytes_payload(
    version: u16,
    name: &str,
    bytes: &[u8],
) -> Result<Vec<u8>, WorkerFault> {
    if version == 0 || bytes.is_empty() {
        return Err(WorkerFault::Protocol);
    }
    let meta = json!({"profile_version":version,"source_kind":name}).to_string();
    FrameKind::LoadFeatures.validate(4 + meta.len() + bytes.len())?;
    let mut payload = Vec::with_capacity(4 + meta.len() + bytes.len());
    payload.extend((meta.len() as u32).to_le_bytes());
    payload.extend(meta.as_bytes());
    payload.extend(bytes);
    Ok(payload)
}

pub fn validate_model(config: &Value, tier: StepTier) -> Result<(), WorkerFault> {
    if config["step_ms"] != tier.ms()
        || config["sample_rate"] != 24000
        || config["model_version"] != super::RuntimeCompatibility::MODEL_VERSION
    {
        return Err(WorkerFault::Protocol);
    }
    Ok(())
}

pub type ProtocolError = WorkerFault;
pub struct ExtractedFeatures {
    pub feature_version: u16,
    pub speaker_consistency: f32,
    pub bytes: zeroize::Zeroizing<Vec<u8>>,
}
pub fn encode_extract_payload(sample_rate: u32, pcm_24k: &[i16]) -> Result<Vec<u8>, ProtocolError> {
    if sample_rate != 24000 || pcm_24k.len() != crate::profile::CLEAN_CLIP_SAMPLES_24K {
        return Err(WorkerFault::Protocol);
    }
    let meta = br#"{"sample_rate":24000}"#;
    let mut bytes = Vec::with_capacity(4 + meta.len() + pcm_24k.len() * 2);
    bytes.extend((meta.len() as u32).to_le_bytes());
    bytes.extend(meta);
    bytes.extend(pcm_24k.iter().flat_map(|s| s.to_le_bytes()));
    Ok(bytes)
}
pub fn decode_features_payload(payload: &[u8]) -> Result<ExtractedFeatures, ProtocolError> {
    #[derive(serde::Deserialize)]
    struct Metadata {
        feature_version: u16,
        speaker_consistency: f32,
    }
    FrameKind::Features.validate(payload.len())?;
    let (prefix, data) = payload
        .split_first_chunk::<4>()
        .ok_or(WorkerFault::Protocol)?;
    let n = u32::from_le_bytes(*prefix) as usize;
    if !(1..=4096).contains(&n) || data.len() <= n {
        return Err(WorkerFault::Protocol);
    }
    let meta: Metadata = serde_json::from_slice(&data[..n]).map_err(|_| WorkerFault::Protocol)?;
    if meta.feature_version != 1 || !(0.0..=1.0).contains(&meta.speaker_consistency) {
        return Err(WorkerFault::Protocol);
    }
    Ok(ExtractedFeatures {
        feature_version: meta.feature_version,
        speaker_consistency: meta.speaker_consistency,
        bytes: zeroize::Zeroizing::new(data[n..].to_vec()),
    })
}
