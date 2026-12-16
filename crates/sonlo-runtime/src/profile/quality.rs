pub const MIN_RECORDING_SAMPLES_24K: usize = 480_000;
pub const MAX_RECORDING_SAMPLES_24K: usize = 720_000;
pub const CLEAN_CLIP_SAMPLES_24K: usize = 240_000;
const FRAME: usize = 480;
const WINDOW: usize = CLEAN_CLIP_SAMPLES_24K / FRAME;
const SPEECH_FLOOR: f64 = 300.0;
#[derive(Debug, PartialEq, Eq, Clone, Copy, thiserror::Error)]
pub enum RecordingQcRejection {
    #[error("voice consent required")]
    ConsentRequired,
    #[error("recording shorter than 20 seconds")]
    TooShort { duration_ms: u32 },
    #[error("recording longer than 30 seconds")]
    TooLong { duration_ms: u32 },
    #[error("recording clipped")]
    ClippingDetected,
    #[error("excessive background noise")]
    ExcessiveNoise,
    #[error("insufficient speech")]
    InsufficientSpeech,
    #[error("multiple speakers detected")]
    OverlappingSpeakers,
    #[error("no clean ten-second segment")]
    NoCleanSegment,
}

struct FrameStats {
    rms: f64,
    crossings: usize,
    clipped: usize,
}
impl FrameStats {
    fn new(samples: &[i16]) -> Self {
        let energy = samples.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>();
        Self {
            rms: (energy / FRAME as f64).sqrt(),
            crossings: samples
                .windows(2)
                .filter(|w| (w[0] < 0) != (w[1] < 0))
                .count(),
            clipped: samples.iter().filter(|v| v.unsigned_abs() >= 32760).count(),
        }
    }
    fn active(&self) -> bool {
        self.rms > SPEECH_FLOOR
    }
}
pub fn validate_and_select_clean_10s(
    pcm_24k: &[i16],
    consent_confirmed: bool,
) -> Result<Vec<i16>, RecordingQcRejection> {
    use RecordingQcRejection::{
        ClippingDetected, ConsentRequired, ExcessiveNoise, InsufficientSpeech, NoCleanSegment,
        OverlappingSpeakers, TooLong, TooShort,
    };
    if !consent_confirmed {
        return Err(ConsentRequired);
    }
    let duration_ms = u32::try_from(pcm_24k.len() / 24).unwrap_or(u32::MAX);
    if pcm_24k.len() < MIN_RECORDING_SAMPLES_24K {
        return Err(TooShort { duration_ms });
    }
    if pcm_24k.len() > MAX_RECORDING_SAMPLES_24K {
        return Err(TooLong { duration_ms });
    }
    let frames: Vec<_> = pcm_24k.chunks_exact(FRAME).map(FrameStats::new).collect();
    if frames.iter().map(|f| f.clipped).sum::<usize>() * 1000 >= pcm_24k.len() {
        return Err(ClippingDetected);
    }
    let mut levels: Vec<_> = frames.iter().map(|f| f.rms).collect();
    levels.sort_unstable_by(f64::total_cmp);
    let active = frames.iter().filter(|f| f.active()).count();
    if active * 2 < frames.len() {
        return Err(InsufficientSpeech);
    }
    let quiet = levels[levels.len() / 10];
    let speech = levels[levels.len() - active / 2];
    let noisy = frames.iter().filter(|f| f.crossings > FRAME / 3).count();
    if noisy * 5 > frames.len() || (quiet > 100.0 && quiet * 4.0 > speech && quiet < speech * 0.95)
    {
        return Err(ExcessiveNoise);
    }
    // Compare sustained 400 ms regions to avoid flagging isolated consonants.
    let regions: Vec<_> = frames
        .chunks_exact(20)
        .map(|group| {
            let mut rates: Vec<_> = group
                .iter()
                .filter(|f| f.active())
                .map(|f| f.crossings)
                .collect();
            rates.sort_unstable();
            (rates.len() >= 15).then(|| rates[rates.len() / 2])
        })
        .collect();
    if regions.windows(2).any(
        |pair| matches!(pair,[Some(a),Some(b)] if a.abs_diff(*b)>48 && a.max(b)> &(a.min(b)*3)),
    ) {
        return Err(OverlappingSpeakers);
    }
    let start = frames
        .windows(WINDOW)
        .enumerate()
        .filter_map(|(i, w)| {
            let count = w
                .iter()
                .filter(|f| f.active() && f.clipped == 0 && f.crossings <= FRAME / 3)
                .count();
            (count * 10 >= WINDOW * 7 && w.iter().all(|f| f.clipped == 0)).then_some((count, i))
        })
        .max_by_key(|&(score, _)| score)
        .ok_or(NoCleanSegment)?
        .1
        * FRAME;
    Ok(pcm_24k[start..start + CLEAN_CLIP_SAMPLES_24K].to_vec())
}
