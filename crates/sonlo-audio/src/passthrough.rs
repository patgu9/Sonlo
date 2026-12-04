//! Raw passthrough pre-buffer (<= 60 ms anti-reread), SPSC live buffer (400 ms), 3 ms fade-out,
//! and PI clock-drift controller clamped to ±0.5% (TR10 / P0-6).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};

/// Producer half of a split `PassthroughBuffer` (owns timestamped pre-buffer & SPSC write end).
pub struct PassthroughProducer {
    sample_rate: u32,
    max_prebuffer_ms: u64,
    max_prebuffer_samples: usize,
    prebuffer_samples: usize,
    prebuffer: VecDeque<(u64, Vec<f32>)>,
    live_prod: HeapProd<f32>,
    flush_epoch: Arc<AtomicU64>,
}

/// Consumer half of a split `PassthroughBuffer` (owns SPSC read end for RT audio output callbacks).
pub struct PassthroughConsumer {
    sample_rate: u32,
    live_cons: HeapCons<f32>,
    flush_epoch: Arc<AtomicU64>,
    seen_flush_epoch: u64,
}

impl PassthroughProducer {
    /// Pushes a timestamped raw f32 block during normal translation, capping history by both
    /// `max_prebuffer_ms` and a hard sample-count cap (`sample_rate * max_prebuffer_ms / 1000`).
    pub fn push_prebuffer(&mut self, start_ts_ms: u64, samples: &[f32]) {
        if self.max_prebuffer_samples == 0 {
            self.clear_prebuffer();
            return;
        }
        if samples.is_empty() {
            return;
        }

        let (adj_ts, kept) = if samples.len() > self.max_prebuffer_samples {
            let dropped = samples.len() - self.max_prebuffer_samples;
            let dropped_ms = if self.sample_rate > 0 {
                ((dropped as u128 * 1000) / u128::from(self.sample_rate)) as u64
            } else {
                0
            };
            (
                start_ts_ms.saturating_add(dropped_ms),
                samples[dropped..].to_vec(),
            )
        } else {
            (start_ts_ms, samples.to_vec())
        };

        self.prebuffer_samples = self.prebuffer_samples.saturating_add(kept.len());
        self.prebuffer.push_back((adj_ts, kept));

        while let Some(&(oldest_ts, _)) = self.prebuffer.front() {
            if adj_ts.saturating_sub(oldest_ts) > self.max_prebuffer_ms
                || self.prebuffer_samples > self.max_prebuffer_samples
            {
                if let Some((_, evicted)) = self.prebuffer.pop_front() {
                    self.prebuffer_samples = self.prebuffer_samples.saturating_sub(evicted.len());
                }
            } else {
                break;
            }
        }
    }

    /// Anti-reread drain: returns only pre-buffered samples strictly at or after `watermark_ms`,
    /// slicing any partial block that straddles `watermark_ms` (preventing syllables already
    /// translated by the model from being re-read raw while preserving post-watermark audio).
    pub fn drain_prebuffer_after(&mut self, watermark_ms: u64) -> Vec<f32> {
        let mut out = Vec::new();
        while let Some((ts, block)) = self.prebuffer.pop_front() {
            self.prebuffer_samples = self.prebuffer_samples.saturating_sub(block.len());
            if ts >= watermark_ms {
                out.extend(block);
            } else if self.sample_rate > 0 {
                let delta_ms = watermark_ms - ts;
                let skip = ((u128::from(delta_ms) * u128::from(self.sample_rate)) / 1000) as usize;
                if skip < block.len() {
                    out.extend_from_slice(&block[skip..]);
                }
            }
        }
        self.prebuffer_samples = 0;
        out
    }

    /// Pushes live passthrough samples into the ring buffer.
    pub fn push_live(&mut self, samples: &[f32]) -> usize {
        self.live_prod.push_slice(samples)
    }

    /// Clears the pre-buffer without touching the consumer side.
    pub fn clear_prebuffer(&mut self) {
        self.prebuffer.clear();
        self.prebuffer_samples = 0;
    }

    /// Clears the pre-buffer and signals the consumer half to discard queued live samples on its
    /// next read (SPSC-safe across threads).
    pub fn request_exit_drain(&mut self) {
        self.clear_prebuffer();
        self.flush_epoch.fetch_add(1, Ordering::AcqRel);
    }

    pub fn prebuffer_samples(&self) -> usize {
        self.prebuffer_samples
    }

    pub fn live_len(&self) -> usize {
        self.live_prod.occupied_len()
    }
}

impl PassthroughConsumer {
    fn sync_flush_epoch(&mut self) {
        let cur = self.flush_epoch.load(Ordering::Acquire);
        if cur != self.seen_flush_epoch {
            self.seen_flush_epoch = cur;
            self.drain_live();
        }
    }

    /// Consumer reads a frame from `PassRB`. On underrun, applies a 3 ms linear fade-out to zero.
    pub fn consumer_read_live(&mut self, out: &mut [f32]) -> usize {
        self.sync_flush_epoch();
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
        self.sync_flush_epoch();
        self.live_cons.skip(count)
    }

    /// Immediately discards all currently queued live samples from the consumer end.
    pub fn drain_live(&mut self) {
        let occ = self.live_cons.occupied_len();
        if occ > 0 {
            self.live_cons.skip(occ);
        }
    }

    pub fn live_len(&self) -> usize {
        self.live_cons.occupied_len()
    }
}

/// Timestamped pre-buffer & live SPSC queue for raw audio passthrough.
pub struct PassthroughBuffer {
    producer: PassthroughProducer,
    consumer: PassthroughConsumer,
}

impl PassthroughBuffer {
    pub fn new(sample_rate: u32, max_prebuffer_ms: u64, live_capacity_ms: u64) -> Self {
        let cap_samples = ((u64::from(sample_rate) * live_capacity_ms) / 1000).max(256) as usize;
        let max_prebuffer_samples = ((u64::from(sample_rate) * max_prebuffer_ms) / 1000) as usize;
        let rb = HeapRb::<f32>::new(cap_samples);
        let (live_prod, live_cons) = rb.split();
        let flush_epoch = Arc::new(AtomicU64::new(0));
        Self {
            producer: PassthroughProducer {
                sample_rate,
                max_prebuffer_ms,
                max_prebuffer_samples,
                prebuffer_samples: 0,
                prebuffer: VecDeque::new(),
                live_prod,
                flush_epoch: Arc::clone(&flush_epoch),
            },
            consumer: PassthroughConsumer {
                sample_rate,
                live_cons,
                flush_epoch,
                seen_flush_epoch: 0,
            },
        }
    }

    /// Splits into lock-free SPSC producer and consumer halves for cross-thread RT usage.
    pub fn split(self) -> (PassthroughProducer, PassthroughConsumer) {
        (self.producer, self.consumer)
    }

    /// Pushes a timestamped raw f32 block during normal translation, capping history to <= 60 ms.
    pub fn push_prebuffer(&mut self, start_ts_ms: u64, samples: &[f32]) {
        self.producer.push_prebuffer(start_ts_ms, samples);
    }

    /// Anti-reread drain: returns only pre-buffered samples strictly AFTER `watermark_ms`
    /// (preventing syllables already translated by the model from being re-read raw!).
    pub fn drain_prebuffer_after(&mut self, watermark_ms: u64) -> Vec<f32> {
        self.producer.drain_prebuffer_after(watermark_ms)
    }

    /// Pushes live passthrough samples into the 400 ms ring buffer.
    pub fn push_live(&mut self, samples: &[f32]) -> usize {
        self.producer.push_live(samples)
    }

    /// Consumer reads a frame from `PassRB`. On underrun, applies a 3 ms linear fade-out to zero.
    pub fn consumer_read_live(&mut self, out: &mut [f32]) -> usize {
        self.consumer.consumer_read_live(out)
    }

    /// Consumer-side overflow drop-oldest helper when queue exceeds high watermark.
    pub fn consumer_drop_oldest(&mut self, count: usize) -> usize {
        self.consumer.consumer_drop_oldest(count)
    }

    pub fn live_len(&self) -> usize {
        self.consumer.live_len()
    }

    /// Drains `PassRB` & clears pre-buffer on exit from `PassthroughLive` so stale raw voice
    /// never leaks into the next PTT press (TR10).
    pub fn drain_on_exit(&mut self) {
        self.producer.clear_prebuffer();
        self.consumer.drain_live();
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
