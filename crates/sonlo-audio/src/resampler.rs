//! Stateful anti-aliased mono resampler backed by `rubato::SincFixedIn`.
//!
//! Replaces stateless per-callback linear decimation (`resample_linear_mono`) on real-time
//! capture (e.g., 48 kHz / 44.1 kHz -> 16 kHz) and downlink playback (24 kHz -> 48 kHz):
//! - Applies a windowed-sinc anti-aliasing low-pass filter so energy above the target Nyquist
//!   frequency (e.g., > 8 kHz for 16 kHz uplink) does not alias into the speech band.
//! - Maintains continuity across arbitrary hardware callback sizes (e.g., 512 frames at 48 kHz
//!   or 44.1 kHz) with zero dropped fractional samples and zero boundary phase clicks.

use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};

/// Continuous stateful mono resampler for real-time audio streams.
pub struct StreamingMonoResampler {
    src_rate: u32,
    dst_rate: u32,
    chunk_size_in: usize,
    resampler: Option<SincFixedIn<f32>>,
    input_accum: Vec<f32>,
    read_pos: usize,
    has_pushed: bool,
    invalid_rates: bool,
}

impl StreamingMonoResampler {
    /// Creates a new stateful mono resampler from `src_rate` to `dst_rate`.
    /// When `src_rate == dst_rate`, operates as a zero-overhead passthrough.
    /// Zero rates or extreme ratios outside `[1/32, 32]` degrade safely to a no-op without OOM.
    pub fn new(src_rate: u32, dst_rate: u32) -> Self {
        let chunk_size_in = ((src_rate as usize) / 100).clamp(160, 2048); // ~10 ms blocks
        let mut invalid_rates = if src_rate == 0 || dst_rate == 0 {
            true
        } else {
            let ratio = f64::from(dst_rate) / f64::from(src_rate);
            !(1.0 / 32.0..=32.0).contains(&ratio)
        };
        let resampler = if !invalid_rates && src_rate != dst_rate {
            let built = Self::try_build_sinc(src_rate, dst_rate, chunk_size_in);
            if built.is_none() {
                invalid_rates = true;
            }
            built
        } else {
            None
        };
        Self {
            src_rate,
            dst_rate,
            chunk_size_in,
            resampler,
            input_accum: Vec::with_capacity(chunk_size_in * 2),
            read_pos: 0,
            has_pushed: false,
            invalid_rates,
        }
    }

    fn try_build_sinc(
        src_rate: u32,
        dst_rate: u32,
        chunk_size_in: usize,
    ) -> Option<SincFixedIn<f32>> {
        let params = SincInterpolationParameters {
            sinc_len: 64,
            f_cutoff: 0.92,
            interpolation: SincInterpolationType::Linear,
            oversampling_factor: 128,
            window: WindowFunction::BlackmanHarris2,
        };
        let ratio = f64::from(dst_rate) / f64::from(src_rate);
        SincFixedIn::<f32>::new(ratio, 1.05, params, chunk_size_in, 1).ok()
    }

    pub fn src_rate(&self) -> u32 {
        self.src_rate
    }

    pub fn dst_rate(&self) -> u32 {
        self.dst_rate
    }

    /// Pushes arbitrary-length mono `f32` samples and returns all newly resampled output frames.
    pub fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        if samples.is_empty() || self.invalid_rates {
            return Vec::new();
        }
        self.has_pushed = true;
        let Some(ref mut rs) = self.resampler else {
            return samples.to_vec();
        };

        self.input_accum.extend_from_slice(samples);
        let mut out = Vec::new();

        while self.input_accum.len().saturating_sub(self.read_pos) >= self.chunk_size_in {
            let end = self.read_pos + self.chunk_size_in;
            let block = &self.input_accum[self.read_pos..end];
            self.read_pos = end;
            if let Ok(resampled) = rs.process(&[block], None) {
                if let Some(mono) = resampled.into_iter().next() {
                    out.extend_from_slice(&mono);
                }
            }
        }

        if self.read_pos > 0 {
            if self.read_pos >= self.input_accum.len() {
                self.input_accum.clear();
                self.read_pos = 0;
            } else if self.read_pos >= self.chunk_size_in * 4 {
                let rem = self.input_accum.len() - self.read_pos;
                self.input_accum.copy_within(self.read_pos.., 0);
                self.input_accum.truncate(rem);
                self.read_pos = 0;
            }
        }
        out
    }

    /// Flushes any residual buffered samples and filter delay tail at turn end, trimming extra
    /// zero-padding added by `rubato::process_partial`, then resets internal state cleanly.
    pub fn flush(&mut self) -> Vec<f32> {
        if !self.has_pushed || self.invalid_rates {
            self.input_accum.clear();
            self.read_pos = 0;
            self.has_pushed = false;
            return Vec::new();
        }
        let Some(ref mut rs) = self.resampler else {
            self.input_accum.clear();
            self.read_pos = 0;
            self.has_pushed = false;
            return Vec::new();
        };

        let rem = &self.input_accum[self.read_pos..];
        let rem_len = rem.len();
        let delay = rs.output_delay();
        let expected_out = ((rem_len as u64 * u64::from(self.dst_rate))
            .div_ceil(u64::from(self.src_rate))) as usize
            + delay;

        let mut out = Vec::new();
        if !rem.is_empty() {
            if let Ok(resampled) = rs.process_partial(Some(&[rem]), None) {
                if let Some(mono) = resampled.into_iter().next() {
                    out.extend_from_slice(&mono);
                }
            }
        }
        if out.len() < expected_out {
            if let Ok(tail) = rs.process_partial::<&[f32]>(None, None) {
                if let Some(mono) = tail.into_iter().next() {
                    out.extend_from_slice(&mono);
                }
            }
        }
        out.truncate(expected_out);
        self.reset();
        out
    }

    /// Discards buffered input and resets filter state so zero samples leak across turns.
    pub fn reset(&mut self) {
        self.input_accum.clear();
        self.read_pos = 0;
        self.has_pushed = false;
        if let Some(ref mut rs) = self.resampler {
            Resampler::reset(rs);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [TC-AUD-005] [Anti-Aliasing Resampler]
    #[test]
    fn resampler_same_rate_passthrough_upsample_and_reset_isolation() {
        // 1. Same-rate passthrough (16k -> 16k)
        let mut passthrough = StreamingMonoResampler::new(16_000, 16_000);
        let input = vec![0.1_f32, -0.2, 0.3, -0.4];
        assert_eq!(passthrough.push(&input), input);
        assert!(passthrough.flush().is_empty());

        // 2. 24 kHz -> 48 kHz upsample preserves ratio (~2x samples)
        let mut up = StreamingMonoResampler::new(24_000, 48_000);
        let tone: Vec<f32> = (0..4800)
            .map(|i| 0.4 * (2.0 * std::f32::consts::PI * 440.0 * (i as f32 / 24_000.0)).sin())
            .collect();
        let mut out = up.push(&tone);
        out.extend(up.flush());
        assert!((out.len() as isize - 9600).abs() <= 160);

        // 3. reset() clears buffered impulse so zero residue leaks into the next turn
        let mut rs = StreamingMonoResampler::new(48_000, 16_000);
        let loud = vec![0.9_f32; 2000];
        let _ = rs.push(&loud);
        rs.reset();
        let mut silence_out = rs.push(&vec![0.0_f32; 2400]);
        silence_out.extend(rs.flush());
        assert!(
            silence_out.iter().all(|&s| s.abs() < 1e-6),
            "reset() must clear all prior filter state"
        );
    }

    /// [TC-AUD-022] [Anti-Aliasing Resampler]
    #[test]
    fn resampler_handles_zero_rate_extreme_ratio_and_idle_flush_safely() {
        // 1. Zero rates & extreme ratios do not panic or OOM
        for (src, dst) in [(0, 16_000), (48_000, 0), (1, 1_000_000), (1_000_000, 1)] {
            let mut rs = StreamingMonoResampler::new(src, dst);
            assert!(rs.push(&[0.5_f32; 512]).is_empty());
            assert!(rs.flush().is_empty());
        }

        // 2. Idle flush before any push (and immediately after reset) emits zero samples
        let mut rs = StreamingMonoResampler::new(24_000, 48_000);
        assert!(rs.flush().is_empty());
        let _ = rs.push(&[0.25_f32; 600]);
        rs.reset();
        assert!(rs.flush().is_empty());
    }

    /// [TC-AUD-062] [Anti-Aliasing Resampler: 250ms Gemini Packet Cadence]
    #[test]
    fn resampler_24k_to_48k_250ms_packets_emit_uniform_blocks_without_odd_even_remainder() {
        let mut rs = StreamingMonoResampler::new(24_000, 48_000);
        let pkt = vec![0.25_f32; 6_000];
        let lens: Vec<usize> = (0..4).map(|_| rs.push(&pkt).len()).collect();
        assert!(
            lens[0] >= 11_900,
            "packet 0 (250ms @ 24kHz) must emit >= 11,900 samples @ 48kHz, got {lens:?}"
        );
        for (idx, &len) in lens.iter().enumerate().skip(1) {
            assert_eq!(
                len, 12_000,
                "packet {idx} must emit exactly 12,000 samples without odd/even remainder alternation (all={lens:?})"
            );
        }
    }
}
