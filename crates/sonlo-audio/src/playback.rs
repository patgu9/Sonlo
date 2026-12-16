//! Pure cross-platform playback DSP primitives: jitter pre-buffer gate, lock-free callback
//! underrun fade puller, linear mono resampling, PCM16 conversion, and sample-rate validation.

use std::sync::atomic::{AtomicUsize, Ordering};

use ringbuf::traits::Consumer;
use sonlo_core::types::SonloError;

mod tagged;
pub use tagged::*;

pub(crate) trait SampleSource {
    fn pop_sample(&mut self) -> Option<f32>;
}
impl SampleSource for ringbuf::HeapCons<f32> {
    fn pop_sample(&mut self) -> Option<f32> {
        self.try_pop()
    }
}
impl SampleSource for TaggedPlaybackConsumer {
    fn pop_sample(&mut self) -> Option<f32> {
        self.try_pop_live_sample()
    }
}

/// Lock-free jitter pre-buffer state machine for real-time audio output callbacks.
///
/// Prevents WebSocket burst jitter (e.g. 40-100 ms inter-packet gaps from Live AI models) from
/// immediately starving audio output callbacks and causing audible syllable/word dropouts:
/// - On utterance onset, holds silence until `initial_prime_samples` (e.g. 120 ms) accumulate,
///   or immediately starts if `draining` is set (short utterances / turn end).
/// - Once primed, plays continuously; if a severe network stall empties the ring mid-utterance,
///   re-arms a shorter `rebuffer_samples` (e.g. 80 ms) cushion before resuming.
#[derive(Debug, Clone)]
pub struct JitterPlaybackGate {
    initial_prime_samples: usize,
    rebuffer_samples: usize,
    primed: bool,
    has_played_once: bool,
}

impl JitterPlaybackGate {
    pub fn for_sample_rate(sample_rate: u32) -> Self {
        let initial_prime_samples = ((sample_rate as usize) * 120) / 1000;
        let rebuffer_samples = ((sample_rate as usize) * 80) / 1000;
        Self {
            initial_prime_samples: initial_prime_samples.max(256),
            rebuffer_samples: rebuffer_samples.max(128),
            primed: false,
            has_played_once: false,
        }
    }

    pub fn with_thresholds(initial_prime_samples: usize, rebuffer_samples: usize) -> Self {
        Self {
            initial_prime_samples: initial_prime_samples.max(1),
            rebuffer_samples: rebuffer_samples.max(1),
            primed: false,
            has_played_once: false,
        }
    }

    /// Returns `true` if the output callback should pop samples from the ring buffer now, or
    /// `false` if it should emit silence while pre-buffering. Also reports whether an unexpected
    /// mid-stream underrun just occurred (ring emptied while `!draining`).
    pub fn should_play(&mut self, available_samples: usize, draining: bool) -> (bool, bool) {
        if self.primed {
            if available_samples > 0 {
                (true, false)
            } else {
                self.primed = false;
                if draining {
                    self.has_played_once = false;
                    (false, false)
                } else {
                    (false, true)
                }
            }
        } else {
            if available_samples == 0 {
                if draining {
                    self.has_played_once = false;
                }
                return (false, false);
            }
            let threshold = if self.has_played_once {
                self.rebuffer_samples
            } else {
                self.initial_prime_samples
            };
            if draining || available_samples >= threshold {
                self.primed = true;
                self.has_played_once = true;
                (true, false)
            } else {
                (false, false)
            }
        }
    }

    /// Records a mid-callback underrun (ring emptied mid-frame while `!draining`),
    /// unpriming the gate so playback re-buffers to `rebuffer_samples` before resuming.
    pub fn on_underrun(&mut self) {
        self.primed = false;
        self.has_played_once = true;
    }

    pub(crate) fn resume_primed(&mut self) {
        self.primed = true;
        self.has_played_once = true;
    }

    pub(crate) fn has_played_once(&self) -> bool {
        self.has_played_once
    }

    /// Records normal end-of-utterance drain completion (ring emptied while `draining`).
    pub fn on_drain_complete(&mut self) {
        self.primed = false;
        self.has_played_once = false;
    }

    pub fn reset(&mut self) {
        self.primed = false;
        self.has_played_once = false;
    }

    pub fn is_primed(&self) -> bool {
        self.primed
    }
}

pub(crate) fn validate_sample_rate(rate: u32, label: &str) -> Result<u32, SonloError> {
    if (8_000..=384_000).contains(&rate) {
        Ok(rate)
    } else {
        Err(SonloError::Audio(format!(
            "invalid {label} sample rate: {rate} Hz (expected 8000..=384000)"
        )))
    }
}

pub(crate) fn fade_samples_for_rate(sample_rate: u32) -> usize {
    (((u64::from(sample_rate) * 3) / 1000) as usize).clamp(16, 256)
}

#[derive(Default)]
struct FadeState {
    origin: f32,
    remaining: usize,
}

#[derive(Default)]
struct PullerState {
    last_sample: f32,
    playing: bool,
    draining: bool,
    fade: FadeState,
    recovery_gap: Option<usize>,
    recovery_budget_used: usize,
    fast_resume_cooldown: usize,
}

pub(crate) struct CallbackUnderrunPuller {
    jitter_gate: JitterPlaybackGate,
    fade_samples: usize,
    packet_frames: usize,
    fast_resume_cooldown_samples: usize,
    state: PullerState,
}

impl CallbackUnderrunPuller {
    pub(crate) fn new(sample_rate: u32) -> Self {
        let packet_frames = (((u64::from(sample_rate) * 20) / 1000) as usize).max(1);
        let fast_resume_cooldown_samples =
            (((u64::from(sample_rate) * 400) / 1000) as usize).max(1);
        Self::with_config(
            JitterPlaybackGate::for_sample_rate(sample_rate),
            fade_samples_for_rate(sample_rate),
            packet_frames,
            fast_resume_cooldown_samples,
        )
    }

    pub(crate) fn monitor_prime_samples(sample_rate: u32) -> usize {
        (((u64::from(sample_rate) * 40) / 1000) as usize).max(256)
    }

    pub(crate) fn for_monitor(sample_rate: u32) -> Self {
        let rebuffer_samples = (((u64::from(sample_rate) * 30) / 1000) as usize).max(128);
        let packet_frames = (((u64::from(sample_rate) * 20) / 1000) as usize).max(1);
        let fast_resume_cooldown_samples =
            (((u64::from(sample_rate) * 400) / 1000) as usize).max(1);
        Self::with_config(
            JitterPlaybackGate::with_thresholds(
                Self::monitor_prime_samples(sample_rate),
                rebuffer_samples,
            ),
            fade_samples_for_rate(sample_rate),
            packet_frames,
            fast_resume_cooldown_samples,
        )
    }

    #[cfg(test)]
    pub(crate) fn with_gate(jitter_gate: JitterPlaybackGate, fade_samples: usize) -> Self {
        Self::with_config(jitter_gate, fade_samples, usize::MAX, 0)
    }

    fn with_config(
        jitter_gate: JitterPlaybackGate,
        fade_samples: usize,
        packet_frames: usize,
        fast_resume_cooldown_samples: usize,
    ) -> Self {
        Self {
            jitter_gate,
            fade_samples: fade_samples.max(1),
            packet_frames,
            fast_resume_cooldown_samples,
            state: PullerState::default(),
        }
    }

    pub(crate) fn reset(&mut self) {
        self.jitter_gate.reset();
        self.state = PullerState::default();
    }

    fn clear_recovery_budget(&mut self) {
        self.state.recovery_gap = None;
        self.state.recovery_budget_used = 0;
        self.state.fast_resume_cooldown = 0;
    }

    #[cfg(test)]
    pub(crate) fn is_primed(&self) -> bool {
        self.jitter_gate.is_primed()
    }

    fn recovery_budget(&self, total_frames: usize) -> usize {
        if total_frames > self.packet_frames {
            total_frames.saturating_mul(2)
        } else {
            total_frames.saturating_add(self.fade_samples)
        }
    }

    fn start_fade_out(&mut self) {
        if self.state.last_sample.abs() > 1e-6 {
            self.state.fade = FadeState {
                origin: self.state.last_sample,
                remaining: self.fade_samples,
            };
        } else {
            self.state.fade = FadeState::default();
        }
    }

    pub(crate) fn begin_tagged(
        &mut self,
        cons: &mut TaggedPlaybackConsumer,
        draining: bool,
        frames: usize,
        underruns: &AtomicUsize,
    ) {
        if cons.sync_epoch() {
            self.reset();
        }
        let cap = self
            .jitter_gate
            .initial_prime_samples
            .max(self.jitter_gate.rebuffer_samples)
            .max(frames);
        self.begin(
            cons.available_live_samples(cap),
            draining,
            frames,
            underruns,
        );
    }

    pub(crate) fn begin(
        &mut self,
        available_samples: usize,
        draining: bool,
        total_frames: usize,
        underruns: &AtomicUsize,
    ) {
        if total_frames == 0 {
            return;
        }

        let was_primed = self.jitter_gate.is_primed();
        let had_played = self.jitter_gate.has_played_once();
        let can_fast_resume = match self.state.recovery_gap {
            Some(gap) if !draining && gap <= self.recovery_budget(total_frames) => {
                available_samples >= total_frames
            }
            Some(_) => {
                self.state.recovery_gap = None;
                false
            }
            None => false,
        };

        let (playing, boundary_underrun) = if can_fast_resume {
            let used = self.state.recovery_gap.unwrap_or(0);
            self.jitter_gate.resume_primed();
            if self.fast_resume_cooldown_samples > 0 {
                self.state.recovery_budget_used = used;
                self.state.fast_resume_cooldown = self.fast_resume_cooldown_samples;
            }
            (true, false)
        } else {
            self.jitter_gate.should_play(available_samples, draining)
        };

        self.state.playing = playing;
        self.state.draining = draining;

        if playing {
            self.state.recovery_gap = None;
            if !was_primed {
                if !can_fast_resume {
                    self.state.recovery_budget_used = 0;
                    self.state.fast_resume_cooldown = 0;
                }
                if had_played || self.state.fade.remaining > 0 {
                    self.state.fade = FadeState {
                        origin: self.state.last_sample,
                        remaining: self.fade_samples,
                    };
                } else {
                    self.state.fade = FadeState::default();
                }
            }
        } else {
            if boundary_underrun {
                underruns.fetch_add(1, Ordering::Relaxed);
                self.state.recovery_gap = Some(self.state.recovery_budget_used);
            } else if draining && available_samples == 0 {
                self.clear_recovery_budget();
            }
            if was_primed {
                self.start_fade_out();
            }
        }
    }

    #[inline]
    pub(crate) fn next_sample(
        &mut self,
        cons: &mut impl SampleSource,
        underruns: &AtomicUsize,
    ) -> f32 {
        if self.state.playing {
            if let Some(v) = cons.pop_sample() {
                if self.state.fast_resume_cooldown > 0 {
                    self.state.fast_resume_cooldown -= 1;
                    if self.state.fast_resume_cooldown == 0 {
                        self.state.recovery_budget_used = 0;
                    }
                }
                let out = if self.state.fade.remaining > 0 {
                    self.state.fade.remaining -= 1;
                    let done = self.fade_samples - self.state.fade.remaining;
                    let alpha = done as f32 / self.fade_samples as f32;
                    self.state.fade.origin + (v - self.state.fade.origin) * alpha
                } else {
                    v
                };
                self.state.last_sample = out;
                return out;
            }
            self.state.playing = false;
            if self.state.draining {
                self.jitter_gate.on_drain_complete();
                self.clear_recovery_budget();
            } else {
                underruns.fetch_add(1, Ordering::Relaxed);
                self.jitter_gate.on_underrun();
                self.state.recovery_gap = Some(self.state.recovery_budget_used);
            }
            self.start_fade_out();
        }

        if let Some(gap) = &mut self.state.recovery_gap {
            *gap = gap.saturating_add(1);
        }

        let out = if self.state.fade.remaining > 0 {
            self.state.fade.remaining -= 1;
            let gain = self.state.fade.remaining as f32 / self.fade_samples as f32;
            self.state.fade.origin * gain
        } else {
            0.0
        };
        self.state.last_sample = out;
        out
    }
}

/// Linear mono resampler (e.g., Sonlo AI Live 24 kHz -> 48 kHz output).
pub fn resample_linear_mono(samples: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if samples.is_empty() || src_rate == 0 || dst_rate == 0 {
        return Vec::new();
    }
    if src_rate == dst_rate {
        return samples.to_vec();
    }
    let out_len = ((samples.len() as u64 * u64::from(dst_rate)) / u64::from(src_rate)) as usize;
    let ratio = f64::from(src_rate) / f64::from(dst_rate);
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let s0 = samples[idx.min(samples.len() - 1)];
        let s1 = samples[(idx + 1).min(samples.len() - 1)];
        out.push(s0 + (s1 - s0) * frac);
    }
    out
}

/// Converts PCM16 mono samples to normalized `f32` (`-1.0..=1.0`).
pub fn pcm16_to_f32(samples: &[i16]) -> Vec<f32> {
    samples.iter().map(|&s| f32::from(s) / 32768.0).collect()
}

#[cfg(test)]
mod quality;

#[cfg(test)]
mod tests {
    use super::*;
    use ringbuf::traits::{Observer, Producer, Split};
    use ringbuf::HeapRb;

    /// [TC-AUD-002]
    #[test]
    fn pcm16_to_f32_and_linear_resampler_handle_boundaries() {
        let converted = pcm16_to_f32(&[i16::MIN, 0, i16::MAX]);
        assert!((converted[0] - (-1.0)).abs() < 1e-6);
        assert_eq!(converted[1], 0.0);
        assert!((converted[2] - (32767.0 / 32768.0)).abs() < 1e-6);

        assert!(resample_linear_mono(&[], 24_000, 48_000).is_empty());
        assert!(resample_linear_mono(&[0.5, -0.5], 0, 48_000).is_empty());
        assert!(resample_linear_mono(&[0.5, -0.5], 24_000, 0).is_empty());

        let same = resample_linear_mono(&[0.25, -0.25, 0.75], 16_000, 16_000);
        assert_eq!(same, vec![0.25, -0.25, 0.75]);

        let upsampled = resample_linear_mono(&[0.0, 1.0], 24_000, 48_000);
        assert_eq!(upsampled.len(), 4);
        assert!((upsampled[0] - 0.0).abs() < 1e-6);
        assert!((upsampled[1] - 0.5).abs() < 1e-6);
        assert!((upsampled[2] - 1.0).abs() < 1e-6);
    }

    /// [TC-AUD-026]
    #[test]
    fn callback_underrun_puller_detects_mid_callback_underrun_and_fades_smoothly() {
        let rb = HeapRb::<f32>::new(512);
        let (mut prod, mut cons) = rb.split();
        for _ in 0..100 {
            let _ = prod.try_push(1.0);
        }

        let mut puller =
            CallbackUnderrunPuller::with_gate(JitterPlaybackGate::with_thresholds(64, 64), 32);
        let underruns = AtomicUsize::new(0);
        let total_frames = 256;

        puller.begin(cons.occupied_len(), false, total_frames, &underruns);
        assert!(puller.is_primed());

        let mut out = Vec::with_capacity(total_frames);
        for _ in 0..total_frames {
            let s = puller.next_sample(&mut cons, &underruns);
            out.push(s);
        }

        assert_eq!(underruns.load(Ordering::Relaxed), 1);
        assert!(
            !puller.is_primed(),
            "mid-callback underrun must unprime JitterPlaybackGate"
        );
        assert!(out[..100].iter().all(|&v| (v - 1.0).abs() < 1e-6));
        for w in out[100..132].windows(2) {
            assert!(w[0] > w[1], "fade must decrease monotonically: {w:?}");
        }
        assert!((out[131] - 0.0).abs() < 1e-6);
        assert!(out[132..].iter().all(|&v| v == 0.0));
    }
}
