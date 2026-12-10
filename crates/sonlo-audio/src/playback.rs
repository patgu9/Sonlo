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
        let initial_prime_samples = ((sample_rate as usize) * 120) / 1000; // 120 ms onset cushion
        let rebuffer_samples = ((sample_rate as usize) * 80) / 1000; // 80 ms underrun re-buffer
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

/// Real-time lock-free sample puller for a single output callback invocation.
/// Detects both callback-boundary and mid-callback underruns, unprimes `JitterPlaybackGate`,
/// and smoothly fades remaining samples down to `0.0` before silence.
pub(crate) struct CallbackUnderrunPuller {
    playing: bool,
    draining: bool,
    fade_samples: usize,
    fade_rem: usize,
    fade_total: usize,
    fade_start: f32,
}

impl CallbackUnderrunPuller {
    pub(crate) fn begin(
        available_samples: usize,
        draining: bool,
        total_frames: usize,
        fade_samples: usize,
        last_sample: f32,
        jitter_gate: &mut JitterPlaybackGate,
        underruns: &AtomicUsize,
    ) -> Self {
        let (playing, boundary_underrun) = jitter_gate.should_play(available_samples, draining);
        let mut fade_rem = 0usize;
        let mut fade_total = 0usize;
        let mut fade_start = 0.0_f32;
        if boundary_underrun {
            underruns.fetch_add(1, Ordering::Relaxed);
            if last_sample.abs() > 1e-6 && total_frames > 0 {
                fade_total = total_frames.min(fade_samples);
                fade_rem = fade_total;
                fade_start = last_sample;
            }
        }
        Self {
            playing,
            draining,
            fade_samples,
            fade_rem,
            fade_total,
            fade_start,
        }
    }

    #[inline]
    pub(crate) fn next_sample(
        &mut self,
        remaining_frames: usize,
        cons: &mut ringbuf::HeapCons<f32>,
        last_sample: &mut f32,
        jitter_gate: &mut JitterPlaybackGate,
        underruns: &AtomicUsize,
    ) -> f32 {
        if self.playing {
            if let Some(v) = cons.try_pop() {
                *last_sample = v;
                return v;
            }
            self.playing = false;
            if self.draining {
                jitter_gate.on_drain_complete();
            } else {
                underruns.fetch_add(1, Ordering::Relaxed);
                jitter_gate.on_underrun();
            }
            if last_sample.abs() > 1e-6 && remaining_frames > 0 {
                self.fade_total = remaining_frames.min(self.fade_samples);
                self.fade_rem = self.fade_total;
                self.fade_start = *last_sample;
            } else {
                *last_sample = 0.0;
                return 0.0;
            }
        }

        if self.fade_rem > 0 {
            self.fade_rem -= 1;
            let gain = self.fade_rem as f32 / self.fade_total as f32;
            let v = self.fade_start * gain;
            *last_sample = v;
            v
        } else {
            *last_sample = 0.0;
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

        let mut gate = JitterPlaybackGate::with_thresholds(64, 64);
        let underruns = AtomicUsize::new(0);
        let mut last_sample = 0.0_f32;
        let total_frames = 256;
        let fade_samples = 32;

        let mut puller = CallbackUnderrunPuller::begin(
            cons.occupied_len(),
            false,
            total_frames,
            fade_samples,
            last_sample,
            &mut gate,
            &underruns,
        );
        assert!(gate.is_primed());

        let mut out = Vec::with_capacity(total_frames);
        for frame_idx in 0..total_frames {
            let s = puller.next_sample(
                total_frames - frame_idx,
                &mut cons,
                &mut last_sample,
                &mut gate,
                &underruns,
            );
            out.push(s);
        }

        assert_eq!(underruns.load(Ordering::Relaxed), 1);
        assert!(
            !gate.is_primed(),
            "mid-callback underrun must unprime JitterPlaybackGate"
        );
        assert!(out[..100].iter().all(|&v| (v - 1.0).abs() < 1e-6));
        // Fade region (frames 100..132) decreases monotonically to 0.0
        for w in out[100..132].windows(2) {
            assert!(w[0] > w[1], "fade must decrease monotonically: {w:?}");
        }
        assert!((out[131] - 0.0).abs() < 1e-6);
        assert!(out[132..].iter().all(|&v| v == 0.0));
    }
}
