//! Upstream-first 3-step barge-in cutoff, `rubato` DSP reset, SPSC consumer stale-chunk dropping,
//! and tail render confirmation with dual timeouts (TR3 / TR20).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};

pub const TAIL_IDLE_TIMEOUT: Duration = Duration::from_secs(3);
pub const TAIL_ABSOLUTE_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone)]
struct TaggedChunk {
    turn_gen: u64,
    start_sample_seq: u64,
    samples: Vec<f32>,
    offset: usize,
}

/// Downlink 24 kHz -> output sample rate pipeline implementing TR20 strict 3-step barge-in cutoff.
pub struct DownlinkPipeline {
    input_rate: u32,
    output_rate: u32,
    chunk_size_in: usize,
    resampler: SincFixedIn<f32>,
    input_accum: Vec<f32>,

    // Producer-side state (audio worker owns DSP & turn gate)
    active_turn_gen: u64,
    next_sample_seq: u64,
    prod: HeapProd<TaggedChunk>,

    // Shared lock-free atomics between producer & output callback consumer
    min_valid_turn_gen: AtomicU64,
    cutoff_confirmed_turn_gen: AtomicU64,
    rendered_sample_seq: AtomicU64,

    // Consumer-side state (output callback exclusively owns read pointer & in-flight chunk!)
    cons: HeapCons<TaggedChunk>,
    in_flight: Option<TaggedChunk>,
}

impl DownlinkPipeline {
    pub fn new(input_rate: u32, output_rate: u32, queue_chunks_capacity: usize) -> Self {
        let chunk_size_in = 480; // 20ms @ 24kHz
        let resampler = Self::build_resampler(input_rate, output_rate, chunk_size_in);
        let rb = HeapRb::<TaggedChunk>::new(queue_chunks_capacity.max(16));
        let (prod, cons) = rb.split();
        Self {
            input_rate,
            output_rate,
            chunk_size_in,
            resampler,
            input_accum: Vec::with_capacity(chunk_size_in * 2),
            active_turn_gen: 1,
            next_sample_seq: 0,
            prod,
            min_valid_turn_gen: AtomicU64::new(1),
            cutoff_confirmed_turn_gen: AtomicU64::new(1),
            rendered_sample_seq: AtomicU64::new(0),
            cons,
            in_flight: None,
        }
    }

    fn build_resampler(
        input_rate: u32,
        output_rate: u32,
        chunk_size_in: usize,
    ) -> SincFixedIn<f32> {
        let params = SincInterpolationParameters {
            sinc_len: 64,
            f_cutoff: 0.92,
            interpolation: SincInterpolationType::Linear,
            oversampling_factor: 128,
            window: WindowFunction::BlackmanHarris2,
        };
        let ratio = f64::from(output_rate) / f64::from(input_rate);
        SincFixedIn::<f32>::new(ratio, 1.05, params, chunk_size_in, 1)
            .expect("valid SincFixedIn resampler parameters")
    }

    /// Producer pushes 24 kHz PCM `i16` samples tagged with immutable `turn_gen`.
    /// Returns `false` if `turn_gen` was already invalidated (Step 1 / Step 2 guard).
    pub fn push_model_audio(&mut self, turn_gen: u64, pcm24k: &[i16]) -> bool {
        if turn_gen < self.active_turn_gen {
            return false;
        }
        self.active_turn_gen = turn_gen;
        for &s in pcm24k {
            self.input_accum.push(f32::from(s) / 32768.0);
        }

        while self.input_accum.len() >= self.chunk_size_in {
            let block: Vec<f32> = self.input_accum.drain(..self.chunk_size_in).collect();
            if let Ok(resampled) = self.resampler.process(&[block], None) {
                if let Some(mono) = resampled.into_iter().next() {
                    self.enqueue_resampled(turn_gen, mono);
                }
            }
        }
        true
    }

    /// Step 1 & Step 2 of TR20:
    /// 1. Invalidate `old_turn_gen` so late packets are rejected at entry.
    /// 2. Stop pushing old samples, clear input accumulator, reset `DownRS` filter history.
    /// 3. Raise `min_valid_turn_gen = new_turn_gen` so output consumer drops in-flight + queued old chunks.
    pub fn abort_turn_and_reset_dsp(&mut self, old_turn_gen: u64, new_turn_gen: u64) {
        debug_assert!(new_turn_gen > old_turn_gen);
        self.active_turn_gen = new_turn_gen;
        self.input_accum.clear();
        // Rebuild/reset resampler completely so zero filter history leaks from old_turn_gen -> new_turn_gen
        self.resampler =
            Self::build_resampler(self.input_rate, self.output_rate, self.chunk_size_in);
        self.min_valid_turn_gen
            .store(new_turn_gen, Ordering::SeqCst);
    }

    /// Normal tail end: flushes residual samples through `DownRS` and returns `final_sample_seq`.
    pub fn mark_turn_complete_and_flush(&mut self, turn_gen: u64) -> u64 {
        if turn_gen < self.active_turn_gen {
            return self.next_sample_seq;
        }
        if !self.input_accum.is_empty() {
            let rem = std::mem::take(&mut self.input_accum);
            if let Ok(resampled) = self.resampler.process_partial(Some(&[rem]), None) {
                if let Some(mono) = resampled.into_iter().next() {
                    self.enqueue_resampled(turn_gen, mono);
                }
            }
        }
        // Flush filter delay tail
        if let Ok(tail) = self.resampler.process_partial::<Vec<f32>>(None, None) {
            if let Some(mono) = tail.into_iter().next() {
                if !mono.is_empty() {
                    self.enqueue_resampled(turn_gen, mono);
                }
            }
        }
        self.next_sample_seq
    }

    fn enqueue_resampled(&mut self, turn_gen: u64, samples: Vec<f32>) {
        if samples.is_empty() {
            return;
        }
        let start_seq = self.next_sample_seq;
        self.next_sample_seq += samples.len() as u64;
        let chunk = TaggedChunk {
            turn_gen,
            start_sample_seq: start_seq,
            samples,
            offset: 0,
        };
        // Non-blocking SPSC push (producer never touches consumer read pointer!)
        let _ = self.prod.try_push(chunk);
    }

    /// Step 3 of TR20 (Consumer side — runs in output callback):
    /// Drops any in-flight partial chunk or queued chunks whose `turn_gen < min_valid_turn_gen`,
    /// confirms cutoff watermark, and fills `out` with valid samples or strict zeros (`0.0`).
    pub fn consumer_read_frame(&mut self, out: &mut [f32]) -> usize {
        let min_turn = self.min_valid_turn_gen.load(Ordering::SeqCst);

        // Drop in-flight partial old chunk immediately!
        if self
            .in_flight
            .as_ref()
            .is_some_and(|c| c.turn_gen < min_turn)
        {
            self.in_flight = None;
        }

        // Drop queued stale chunks strictly from consumer side
        while let Some(front) = self.cons.try_peek() {
            if front.turn_gen < min_turn {
                let _ = self.cons.try_pop();
            } else {
                break;
            }
        }
        self.cutoff_confirmed_turn_gen
            .store(min_turn, Ordering::SeqCst);

        let mut written = 0usize;
        while written < out.len() {
            if self.in_flight.is_none() {
                match self.cons.try_pop() {
                    Some(c) if c.turn_gen >= min_turn => self.in_flight = Some(c),
                    Some(_) => continue,
                    None => break,
                }
            }

            if let Some(chunk) = &mut self.in_flight {
                let avail = chunk.samples.len() - chunk.offset;
                let need = out.len() - written;
                let take = avail.min(need);
                out[written..written + take]
                    .copy_from_slice(&chunk.samples[chunk.offset..chunk.offset + take]);
                chunk.offset += take;
                written += take;

                let rendered = chunk.start_sample_seq + chunk.offset as u64;
                self.rendered_sample_seq.store(rendered, Ordering::SeqCst);

                if chunk.offset >= chunk.samples.len() {
                    self.in_flight = None;
                }
            }
        }

        // Fill remainder with strict silence
        for s in &mut out[written..] {
            *s = 0.0;
        }
        written
    }

    pub fn is_cutoff_confirmed(&self, turn_gen: u64) -> bool {
        self.cutoff_confirmed_turn_gen.load(Ordering::SeqCst) >= turn_gen
    }

    pub fn rendered_sample_seq(&self) -> u64 {
        self.rendered_sample_seq.load(Ordering::SeqCst)
    }

    pub fn has_pending_samples(&self) -> bool {
        self.in_flight.is_some() || !self.cons.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TailEndCheck {
    Playing,
    WaitingHardwareMargin,
    Completed,
    IdleTimeoutComplete,
    AbsoluteTimeoutProtocolError,
}

/// Tail playback completion tracker with render confirmation + 3.0s idle / 15.0s absolute guards (TR20).
#[derive(Debug, Clone)]
pub struct TailState {
    pub turn_gen: u64,
    released_at: Duration,
    last_audio_chunk_at: Option<Duration>,
    final_sample_seq: Option<u64>,
    rendered_reached_at: Option<Duration>,
    hw_period: Duration,
}

impl TailState {
    pub fn start(turn_gen: u64, released_at: Duration, hw_period: Duration) -> Self {
        Self {
            turn_gen,
            released_at,
            last_audio_chunk_at: None,
            final_sample_seq: None,
            rendered_reached_at: None,
            hw_period,
        }
    }

    pub fn on_audio_chunk_received(&mut self, now: Duration) {
        self.last_audio_chunk_at = Some(now);
    }

    pub fn on_server_turn_complete(&mut self, final_sample_seq: u64) {
        self.final_sample_seq = Some(final_sample_seq);
    }

    pub fn check(
        &mut self,
        now: Duration,
        rendered_sample_seq: u64,
        has_pending_samples: bool,
    ) -> TailEndCheck {
        // 1. Absolute 15.0 s deadline from t_release -> protocol error regardless of server activity
        if now >= self.released_at + TAIL_ABSOLUTE_TIMEOUT {
            return TailEndCheck::AbsoluteTimeoutProtocolError;
        }

        // 2. Normal server completion + consumer rendered_sample_seq >= final_sample_seq + 1 hw period
        if let Some(final_seq) = self.final_sample_seq {
            if rendered_sample_seq >= final_seq && !has_pending_samples {
                match self.rendered_reached_at {
                    None => {
                        self.rendered_reached_at = Some(now);
                        return TailEndCheck::WaitingHardwareMargin;
                    }
                    Some(reached) if now >= reached + self.hw_period => {
                        return TailEndCheck::Completed;
                    }
                    Some(_) => return TailEndCheck::WaitingHardwareMargin,
                }
            }
        }

        // 3. Idle 3.0 s timeout from max(t_release, t_last_audio_chunk_received), ONLY when DownRB is empty!
        let anchor = self
            .last_audio_chunk_at
            .map_or(self.released_at, |t| t.max(self.released_at));
        if !has_pending_samples && now >= anchor + TAIL_IDLE_TIMEOUT {
            return TailEndCheck::IdleTimeoutComplete;
        }

        TailEndCheck::Playing
    }
}

#[derive(Debug, Clone)]
struct QueuedTurnAudio {
    turn_gen: u64,
    completed: bool,
    chunks: VecDeque<Vec<i16>>,
}

/// Strictly-ordered multi-turn FIFO downlink audio queue (Solution A: non-interrupting sequential
/// playback).
///
/// While an earlier turn (head of the queue) is still translating/draining, later turns buffer
/// their 24 kHz PCM chunks in strict turn order without cutting off or overlapping the earlier
/// turn. When the head turn completes (`mark_turn_complete`), all ready subsequent turns flush
/// into the output sink in FIFO order. Safety cutoffs (`force_release_ptt` / `stop_session`)
/// still clear the entire queue immediately via `clear_all`.
#[derive(Debug, Default)]
pub struct OrderedTurnAudioQueue {
    turns: VecDeque<QueuedTurnAudio>,
}

impl OrderedTurnAudioQueue {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a turn in FIFO playback order (idempotent if already queued).
    pub fn enqueue_turn(&mut self, turn_gen: u64) {
        if self.turns.iter().any(|t| t.turn_gen == turn_gen) {
            return;
        }
        self.turns.push_back(QueuedTurnAudio {
            turn_gen,
            completed: false,
            chunks: VecDeque::new(),
        });
    }

    /// Pushes a 24 kHz mono PCM chunk for `turn_gen`.
    /// - If `turn_gen` is currently the head turn, returns the chunk immediately for playback.
    /// - Otherwise, buffers it in turn order so it never interrupts or mixes with the head turn.
    pub fn push_audio(&mut self, turn_gen: u64, pcm24k: Vec<i16>) -> Vec<Vec<i16>> {
        if pcm24k.is_empty() {
            return Vec::new();
        }
        if !self.turns.iter().any(|t| t.turn_gen == turn_gen) {
            self.enqueue_turn(turn_gen);
        }
        if self.turns.front().is_some_and(|t| t.turn_gen == turn_gen) {
            return vec![pcm24k];
        }
        if let Some(slot) = self.turns.iter_mut().find(|t| t.turn_gen == turn_gen) {
            slot.chunks.push_back(pcm24k);
        }
        Vec::new()
    }

    /// Marks `turn_gen` complete (all server audio received for this turn).
    /// Returns any newly-unblocked `(turn_gen, chunks)` batches in strict FIFO order so the
    /// caller can write them directly behind the completed turn (optionally with a short pause).
    pub fn mark_turn_complete(&mut self, turn_gen: u64) -> Vec<(u64, Vec<Vec<i16>>)> {
        if let Some(slot) = self.turns.iter_mut().find(|t| t.turn_gen == turn_gen) {
            slot.completed = true;
        }
        let mut released = Vec::new();
        while let Some(front) = self.turns.front_mut() {
            if !front.chunks.is_empty() {
                let drained: Vec<Vec<i16>> = front.chunks.drain(..).collect();
                released.push((front.turn_gen, drained));
            }
            if front.completed {
                self.turns.pop_front();
            } else {
                break;
            }
        }
        released
    }

    /// Cancels a single turn (e.g., silent discard or disconnected turn) without disturbing
    /// earlier active playback, and promotes subsequent ready chunks if it was at the head.
    pub fn cancel_turn(&mut self, turn_gen: u64) -> Vec<(u64, Vec<Vec<i16>>)> {
        if let Some(pos) = self.turns.iter().position(|t| t.turn_gen == turn_gen) {
            self.turns.remove(pos);
        }
        let mut released = Vec::new();
        while let Some(front) = self.turns.front_mut() {
            if !front.chunks.is_empty() {
                let drained: Vec<Vec<i16>> = front.chunks.drain(..).collect();
                released.push((front.turn_gen, drained));
            }
            if front.completed {
                self.turns.pop_front();
            } else {
                break;
            }
        }
        released
    }

    /// Safety cutoff (TR19): immediately discards all queued turns & buffered audio.
    pub fn clear_all(&mut self) {
        self.turns.clear();
    }

    pub fn head_turn_gen(&self) -> Option<u64> {
        self.turns.front().map(|t| t.turn_gen)
    }

    pub fn is_empty(&self) -> bool {
        self.turns.is_empty()
    }

    pub fn len(&self) -> usize {
        self.turns.len()
    }

    pub fn buffered_chunks_for(&self, turn_gen: u64) -> usize {
        self.turns
            .iter()
            .find(|t| t.turn_gen == turn_gen)
            .map_or(0, |t| t.chunks.len())
    }
}
