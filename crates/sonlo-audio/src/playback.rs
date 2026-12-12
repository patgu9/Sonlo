//! Pure cross-platform playback DSP primitives: jitter pre-buffer gate, lock-free callback
//! underrun fade puller, linear mono resampling, PCM16 conversion, and sample-rate validation.

use std::sync::atomic::{AtomicUsize, Ordering};

use ringbuf::traits::Consumer;
use sonlo_core::types::SonloError;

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

pub(crate) struct CallbackUnderrunPuller {
    jitter_gate: JitterPlaybackGate,
    fade_samples: usize,
    last_sample: f32,
    playing: bool,
    draining: bool,
    fade_out_rem: usize,
    fade_out_total: usize,
    fade_out_start: f32,
    fade_in_rem: usize,
    fade_in_total: usize,
    fade_in_from: f32,
    had_mid_callback_underrun: bool,
    shortage_frames: usize,
    needs_resume_ramp: bool,
}

impl CallbackUnderrunPuller {
    pub(crate) fn new(sample_rate: u32) -> Self {
        Self::with_gate(
            JitterPlaybackGate::for_sample_rate(sample_rate),
            fade_samples_for_rate(sample_rate),
        )
    }

    pub(crate) fn with_gate(jitter_gate: JitterPlaybackGate, fade_samples: usize) -> Self {
        Self {
            jitter_gate,
            fade_samples: fade_samples.max(1),
            last_sample: 0.0,
            playing: false,
            draining: false,
            fade_out_rem: 0,
            fade_out_total: 0,
            fade_out_start: 0.0,
            fade_in_rem: 0,
            fade_in_total: 0,
            fade_in_from: 0.0,
            had_mid_callback_underrun: false,
            shortage_frames: 0,
            needs_resume_ramp: false,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.jitter_gate.reset();
        self.last_sample = 0.0;
        self.playing = false;
        self.draining = false;
        self.fade_out_rem = 0;
        self.fade_out_total = 0;
        self.fade_out_start = 0.0;
        self.fade_in_rem = 0;
        self.fade_in_total = 0;
        self.fade_in_from = 0.0;
        self.had_mid_callback_underrun = false;
        self.shortage_frames = 0;
        self.needs_resume_ramp = false;
    }

    #[cfg(test)]
    pub(crate) fn is_primed(&self) -> bool {
        self.jitter_gate.is_primed()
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
        let can_fast_resume = self.had_mid_callback_underrun
            && self.shortage_frames > 0
            && self.shortage_frames <= self.fade_samples;
        self.had_mid_callback_underrun = false;
        self.shortage_frames = 0;

        let was_primed = self.jitter_gate.is_primed();
        let (playing, boundary_underrun) = if can_fast_resume && available_samples >= total_frames {
            self.jitter_gate.resume_primed();
            (true, false)
        } else {
            self.jitter_gate.should_play(available_samples, draining)
        };

        self.playing = playing;
        self.draining = draining;

        if playing {
            let resuming_from_active_fade = self.fade_out_rem > 0;
            self.fade_out_rem = 0;
            self.fade_out_total = 0;
            self.fade_out_start = 0.0;

            if !was_primed && (self.needs_resume_ramp || resuming_from_active_fade) {
                self.fade_in_total = self.fade_samples;
                self.fade_in_rem = self.fade_samples;
                self.fade_in_from = self.last_sample;
                self.needs_resume_ramp = false;
            }
        } else {
            if boundary_underrun {
                underruns.fetch_add(1, Ordering::Relaxed);
                self.needs_resume_ramp = true;
            } else if draining && available_samples == 0 {
                self.needs_resume_ramp = false;
            }
            if was_primed {
                self.fade_in_rem = 0;
                self.fade_in_total = 0;
                self.fade_in_from = 0.0;
                if self.last_sample.abs() > 1e-6 && self.fade_out_rem == 0 {
                    self.fade_out_total = self.fade_samples;
                    self.fade_out_rem = self.fade_samples;
                    self.fade_out_start = self.last_sample;
                }
            }
        }
    }

    #[inline]
    pub(crate) fn next_sample(
        &mut self,
        cons: &mut ringbuf::HeapCons<f32>,
        underruns: &AtomicUsize,
    ) -> f32 {
        if self.playing {
            if let Some(v) = cons.try_pop() {
                let out = if self.fade_in_rem > 0 {
                    self.fade_in_rem -= 1;
                    let done = self.fade_in_total - self.fade_in_rem;
                    let alpha = done as f32 / self.fade_in_total as f32;
                    self.fade_in_from + (v - self.fade_in_from) * alpha
                } else {
                    v
                };
                self.last_sample = out;
                return out;
            }
            self.playing = false;
            self.fade_in_rem = 0;
            self.fade_in_total = 0;
            self.fade_in_from = 0.0;
            if self.draining {
                self.jitter_gate.on_drain_complete();
                self.needs_resume_ramp = false;
            } else {
                underruns.fetch_add(1, Ordering::Relaxed);
                self.jitter_gate.on_underrun();
                self.had_mid_callback_underrun = true;
                self.needs_resume_ramp = true;
            }
            if self.last_sample.abs() > 1e-6 {
                self.fade_out_total = self.fade_samples;
                self.fade_out_rem = self.fade_samples;
                self.fade_out_start = self.last_sample;
            }
        }

        if self.had_mid_callback_underrun {
            self.shortage_frames = self.shortage_frames.saturating_add(1);
        }

        if self.fade_out_rem > 0 {
            self.fade_out_rem -= 1;
            let gain = self.fade_out_rem as f32 / self.fade_out_total as f32;
            let v = self.fade_out_start * gain;
            self.last_sample = v;
            v
        } else {
            self.last_sample = 0.0;
            0.0
        }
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

    /// [TC-AUD-002] [Audio Math Helpers]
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

    /// [TC-AUD-026] [TR20]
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
