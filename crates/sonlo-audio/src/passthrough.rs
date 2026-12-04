//! Raw passthrough pre-buffer (<= 60 ms anti-reread), SPSC live buffer (400 ms), 3 ms fade-out,
//! and PI clock-drift controller clamped to ±0.5% (TR10 / P0-6).

use std::collections::VecDeque;

use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};

/// Timestamped pre-buffer & live SPSC queue for raw audio passthrough.
pub struct PassthroughBuffer {
    sample_rate: u32,
    max_prebuffer_ms: u64,
    prebuffer: VecDeque<(u64, Vec<f32>)>,
    live_prod: HeapProd<f32>,
    live_cons: HeapCons<f32>,
}

impl PassthroughBuffer {
    pub fn new(sample_rate: u32, max_prebuffer_ms: u64, live_capacity_ms: u64) -> Self {
        let cap_samples = ((u64::from(sample_rate) * live_capacity_ms) / 1000).max(256) as usize;
        let rb = HeapRb::<f32>::new(cap_samples);
        let (live_prod, live_cons) = rb.split();
        Self {
            sample_rate,
            max_prebuffer_ms,
            prebuffer: VecDeque::new(),
            live_prod,
            live_cons,
        }
    }

    /// Pushes a timestamped raw f32 block during normal translation, capping history to <= 60 ms.
    pub fn push_prebuffer(&mut self, start_ts_ms: u64, samples: &[f32]) {
        self.prebuffer.push_back((start_ts_ms, samples.to_vec()));
        while let Some(&(oldest_ts, _)) = self.prebuffer.front() {
            if start_ts_ms.saturating_sub(oldest_ts) > self.max_prebuffer_ms {
                self.prebuffer.pop_front();
            } else {
                break;
            }
        }
    }

    /// Anti-reread drain: returns only pre-buffered samples strictly AFTER `watermark_ms`
    /// (preventing syllables already translated by the model from being re-read raw!).
    pub fn drain_prebuffer_after(&mut self, watermark_ms: u64) -> Vec<f32> {
        let mut out = Vec::new();
        while let Some((ts, block)) = self.prebuffer.pop_front() {
            if ts >= watermark_ms {
                out.extend(block);
            }
        }
        out
    }

    /// Pushes live passthrough samples into the 400 ms ring buffer.
    pub fn push_live(&mut self, samples: &[f32]) -> usize {
        self.live_prod.push_slice(samples)
    }

    /// Consumer reads a frame from `PassRB`. On underrun, applies a 3 ms linear fade-out to zero.
    pub fn consumer_read_live(&mut self, out: &mut [f32]) -> usize {
        let n = self.live_cons.pop_slice(out);
        if n < out.len() {
            // Apply <= 3ms fade-out on the tail of what was read to avoid clicks
            let fade_len = ((self.sample_rate as usize * 3) / 1000).min(n);
            if fade_len > 0 {
                let start = n - fade_len;
                for i in 0..fade_len {
                    let gain = 1.0 - (i as f32 / fade_len as f32);
                    out[start + i] *= gain;
                }
            }
            for s in &mut out[n..] {
                *s = 0.0;
            }
        }
        n
    }

    /// Consumer-side overflow drop-oldest helper when queue exceeds high watermark.
    pub fn consumer_drop_oldest(&mut self, count: usize) -> usize {
        self.live_cons.skip(count)
    }

    pub fn live_len(&self) -> usize {
        self.live_cons.occupied_len()
    }

    /// Drains `PassRB` & clears pre-buffer on exit from `PassthroughLive` so stale raw voice
    /// never leaks into the next PTT press (TR10).
    pub fn drain_on_exit(&mut self) {
        self.prebuffer.clear();
        let occ = self.live_cons.occupied_len();
        if occ > 0 {
            self.live_cons.skip(occ);
        }
    }
}

/// Slow PI clock-drift controller clamped strictly to ±0.5% (`0.995..=1.005`, TR10).
#[derive(Debug, Clone)]
pub struct ClockDriftController {
    target_level_ms: f64,
    kp: f64,
    ki: f64,
    integral: f64,
}

impl ClockDriftController {
    pub fn new(target_level_ms: f64) -> Self {
        Self {
            target_level_ms,
            kp: 0.000_05,
            ki: 0.000_002,
            integral: 0.0,
        }
    }

    /// Updates PI loop from observed moving-average queue level (ms) and returns clamped
    /// asynchronous resampling ratio in `[0.995, 1.005]`.
    pub fn update(&mut self, observed_level_ms: f64) -> f64 {
        let error = observed_level_ms - self.target_level_ms;
        self.integral = (self.integral + error).clamp(-2000.0, 2000.0);
        let delta = self.kp * error + self.ki * self.integral;
        (1.0 + delta).clamp(0.995, 1.005)
    }

    pub fn reset(&mut self) {
        self.integral = 0.0;
    }
}
