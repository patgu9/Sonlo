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
}

impl StreamingMonoResampler {
    /// Creates a new stateful mono resampler from `src_rate` to `dst_rate`.
    /// When `src_rate == dst_rate`, operates as a zero-overhead passthrough.
    pub fn new(src_rate: u32, dst_rate: u32) -> Self {
        let chunk_size_in = ((src_rate as usize) / 50).clamp(160, 2048); // ~20 ms blocks
        let resampler = if src_rate > 0 && dst_rate > 0 && src_rate != dst_rate {
            Some(Self::build_sinc(src_rate, dst_rate, chunk_size_in))
        } else {
            None
        };
        Self {
            src_rate,
            dst_rate,
            chunk_size_in,
            resampler,
            input_accum: Vec::with_capacity(chunk_size_in * 2),
        }
    }

    fn build_sinc(src_rate: u32, dst_rate: u32, chunk_size_in: usize) -> SincFixedIn<f32> {
        let params = SincInterpolationParameters {
            sinc_len: 64,
            f_cutoff: 0.92,
            interpolation: SincInterpolationType::Linear,
            oversampling_factor: 128,
            window: WindowFunction::BlackmanHarris2,
        };
        let ratio = f64::from(dst_rate) / f64::from(src_rate);
        SincFixedIn::<f32>::new(ratio, 1.05, params, chunk_size_in, 1)
            .expect("valid SincFixedIn resampler parameters")
    }

    pub fn src_rate(&self) -> u32 {
        self.src_rate
    }

    pub fn dst_rate(&self) -> u32 {
        self.dst_rate
    }

    /// Pushes arbitrary-length mono `f32` samples and returns all newly resampled output frames.
    pub fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        if samples.is_empty() {
            return Vec::new();
        }
        let Some(ref mut rs) = self.resampler else {
            return samples.to_vec();
        };

        self.input_accum.extend_from_slice(samples);
        let mut out = Vec::new();

        while self.input_accum.len() >= self.chunk_size_in {
            let block: Vec<f32> = self.input_accum.drain(..self.chunk_size_in).collect();
            if let Ok(resampled) = rs.process(&[block], None) {
                if let Some(mono) = resampled.into_iter().next() {
                    out.extend_from_slice(&mono);
                }
            }
        }
        out
    }

    /// Flushes any residual buffered samples and filter delay tail at turn end, trimming extra
    /// zero-padding added by `rubato::process_partial`, then resets internal state cleanly.
    pub fn flush(&mut self) -> Vec<f32> {
        let Some(ref mut rs) = self.resampler else {
            self.input_accum.clear();
            return Vec::new();
        };

        let rem_len = self.input_accum.len();
        let delay = rs.output_delay();
        let expected_out = ((rem_len as u64 * u64::from(self.dst_rate))
            .div_ceil(u64::from(self.src_rate))) as usize
            + delay;

        let mut out = Vec::new();
        if !self.input_accum.is_empty() {
            let rem = std::mem::take(&mut self.input_accum);
            if let Ok(resampled) = rs.process_partial(Some(&[rem]), None) {
                if let Some(mono) = resampled.into_iter().next() {
                    out.extend_from_slice(&mono);
                }
            }
        }
        if out.len() < expected_out {
            if let Ok(tail) = rs.process_partial::<Vec<f32>>(None, None) {
                if let Some(mono) = tail.into_iter().next() {
                    out.extend_from_slice(&mono);
                }
            }
        }
        out.truncate(expected_out);
        self.reset();
        out
    }

    /// Discards buffered input and rebuilds filter state so zero samples leak across turns.
    pub fn reset(&mut self) {
        self.input_accum.clear();
        if self.resampler.is_some() {
            self.resampler = Some(Self::build_sinc(
                self.src_rate,
                self.dst_rate,
                self.chunk_size_in,
            ));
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
}
