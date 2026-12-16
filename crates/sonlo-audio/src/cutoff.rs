//! Downlink cutoff and tail rendering. The producer rejects stale packets and resets
//! the resampler before the output callback discards stale frames.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};

pub const TAIL_IDLE_TIMEOUT: Duration = Duration::from_secs(3);
pub const TAIL_ABSOLUTE_TIMEOUT: Duration = Duration::from_secs(15);
pub const MAX_FRAME_SAMPLES: usize = 512;

/// Fixed-size `Copy` frame for lock-free SPSC transfer with zero RT heap allocation or `free()`.
#[derive(Debug, Clone, Copy)]
struct TaggedFrame {
    turn_gen: u64,
    start_sample_seq: u64,
    len: usize,
    offset: usize,
    samples: [f32; MAX_FRAME_SAMPLES],
}

struct DownlinkShared {
    min_valid_turn_gen: AtomicU64,
    cutoff_confirmed_turn_gen: AtomicU64,
    rendered_sample_seq: AtomicU64,
}

/// Producer half of `DownlinkPipeline` (audio worker owns DSP, resampling & turn gate).
pub struct DownlinkProducer {
    input_rate: u32,
    output_rate: u32,
    chunk_size_in: usize,
    resampler: Option<SincFixedIn<f32>>,
    invalid_rates: bool,
    input_accum: Vec<f32>,
    input_read_pos: usize,
    has_pushed: bool,
    active_turn_gen: u64,
    next_sample_seq: u64,
    prod: HeapProd<TaggedFrame>,
    shared: Arc<DownlinkShared>,
}

/// Consumer half of `DownlinkPipeline` (RT output callback exclusively owns read pointer & in-flight frame).
pub struct DownlinkConsumer {
    cons: HeapCons<TaggedFrame>,
    in_flight: Option<TaggedFrame>,
    shared: Arc<DownlinkShared>,
}

impl DownlinkProducer {
    fn try_build_resampler(
        input_rate: u32,
        output_rate: u32,
        chunk_size_in: usize,
    ) -> Option<SincFixedIn<f32>> {
        if input_rate == 0 || output_rate == 0 || input_rate == output_rate {
            return None;
        }
        let ratio = f64::from(output_rate) / f64::from(input_rate);
        if !(1.0 / 32.0..=32.0).contains(&ratio) {
            return None;
        }
        let params = SincInterpolationParameters {
            sinc_len: 64,
            f_cutoff: 0.92,
            interpolation: SincInterpolationType::Linear,
            oversampling_factor: 128,
            window: WindowFunction::BlackmanHarris2,
        };
        SincFixedIn::<f32>::new(ratio, 1.05, params, chunk_size_in, 1).ok()
    }

    /// Accepts 24 kHz PCM tagged with `turn_gen`. Returns `false` for an older generation
    /// or invalid pipeline sample rates.
    pub fn push_model_audio(&mut self, turn_gen: u64, pcm24k: &[i16]) -> bool {
        if self.invalid_rates || turn_gen < self.active_turn_gen {
            return false;
        }
        self.active_turn_gen = turn_gen;
        if pcm24k.is_empty() {
            return true;
        }
        self.has_pushed = true;

        if self.resampler.is_none() {
            let mono: Vec<f32> = pcm24k.iter().map(|&s| f32::from(s) / 32768.0).collect();
            self.enqueue_resampled(turn_gen, &mono);
            return true;
        }

        for &s in pcm24k {
            self.input_accum.push(f32::from(s) / 32768.0);
        }

        let mut produced = Vec::new();
        while self.input_accum.len().saturating_sub(self.input_read_pos) >= self.chunk_size_in {
            let end = self.input_read_pos + self.chunk_size_in;
            let block = &self.input_accum[self.input_read_pos..end];
            self.input_read_pos = end;
            if let Some(ref mut rs) = self.resampler {
                if let Ok(resampled) = rs.process(&[block], None) {
                    if let Some(mono) = resampled.into_iter().next() {
                        produced.extend_from_slice(&mono);
                    }
                }
            }
        }
        if self.input_read_pos > 0 {
            if self.input_read_pos >= self.input_accum.len() {
                self.input_accum.clear();
                self.input_read_pos = 0;
            } else if self.input_read_pos >= self.chunk_size_in * 4 {
                let rem = self.input_accum.len() - self.input_read_pos;
                self.input_accum.copy_within(self.input_read_pos.., 0);
                self.input_accum.truncate(rem);
                self.input_read_pos = 0;
            }
        }
        if !produced.is_empty() {
            self.enqueue_resampled(turn_gen, &produced);
        }
        true
    }

    /// Rejects packets older than `new_turn_gen` and clears buffered input and filter history.
    /// Only the consumer can discard stale queued and partially played frames.
    pub fn abort_turn_and_reset_dsp(&mut self, old_turn_gen: u64, new_turn_gen: u64) {
        debug_assert!(new_turn_gen > old_turn_gen);
        self.active_turn_gen = new_turn_gen;
        self.input_accum.clear();
        self.input_read_pos = 0;
        self.has_pushed = false;
        if let Some(ref mut rs) = self.resampler {
            Resampler::reset(rs);
        }
        self.shared
            .min_valid_turn_gen
            .store(new_turn_gen, Ordering::SeqCst);
    }

    /// Flushes the remaining input, retaining the filter delay but trimming excess padding.
    /// Resets the resampler and returns the final sample sequence for render confirmation.
    pub fn mark_turn_complete_and_flush(&mut self, turn_gen: u64) -> u64 {
        if self.invalid_rates || turn_gen < self.active_turn_gen || !self.has_pushed {
            return self.next_sample_seq;
        }

        let mut flushed = Vec::new();
        if let Some(ref mut rs) = self.resampler {
            let rem = &self.input_accum[self.input_read_pos..];
            let rem_len = rem.len();
            let delay = rs.output_delay();
            let expected_out = ((rem_len as u64 * u64::from(self.output_rate))
                .div_ceil(u64::from(self.input_rate))) as usize
                + delay;

            if !rem.is_empty() {
                if let Ok(resampled) = rs.process_partial(Some(&[rem]), None) {
                    if let Some(mono) = resampled.into_iter().next() {
                        flushed.extend_from_slice(&mono);
                    }
                }
            }
            if flushed.len() < expected_out {
                if let Ok(tail) = rs.process_partial::<&[f32]>(None, None) {
                    if let Some(mono) = tail.into_iter().next() {
                        flushed.extend_from_slice(&mono);
                    }
                }
            }
            flushed.truncate(expected_out);
            Resampler::reset(rs);
        }

        self.input_accum.clear();
        self.input_read_pos = 0;
        self.has_pushed = false;

        if !flushed.is_empty() {
            self.enqueue_resampled(turn_gen, &flushed);
        }
        self.next_sample_seq
    }

    fn enqueue_resampled(&mut self, turn_gen: u64, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        for slice in samples.chunks(MAX_FRAME_SAMPLES) {
            let mut buf = [0.0_f32; MAX_FRAME_SAMPLES];
            buf[..slice.len()].copy_from_slice(slice);
            let frame = TaggedFrame {
                turn_gen,
                start_sample_seq: self.next_sample_seq,
                len: slice.len(),
                offset: 0,
                samples: buf,
            };
            // Counting dropped frames would make the final render sequence unreachable on overflow.
            if self.prod.try_push(frame).is_ok() {
                self.next_sample_seq += slice.len() as u64;
            }
        }
    }

    pub fn is_cutoff_confirmed(&self, turn_gen: u64) -> bool {
        self.shared.cutoff_confirmed_turn_gen.load(Ordering::SeqCst) >= turn_gen
    }

    pub fn rendered_sample_seq(&self) -> u64 {
        self.shared.rendered_sample_seq.load(Ordering::SeqCst)
    }
}

impl DownlinkConsumer {
    /// Discards stale partial and queued frames, then confirms the cutoff generation.
    /// Fills `out` with valid samples and pads with silence without allocating or freeing memory.
    pub fn consumer_read_frame(&mut self, out: &mut [f32]) -> usize {
        let min_turn = self.shared.min_valid_turn_gen.load(Ordering::SeqCst);

        if self
            .in_flight
            .as_ref()
            .is_some_and(|c| c.turn_gen < min_turn)
        {
            self.in_flight = None;
        }

        while let Some(front) = self.cons.try_peek() {
            if front.turn_gen < min_turn {
                let _ = self.cons.try_pop();
            } else {
                break;
            }
        }
        self.shared
            .cutoff_confirmed_turn_gen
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

            if let Some(frame) = &mut self.in_flight {
                let avail = frame.len.saturating_sub(frame.offset);
                let need = out.len() - written;
                let take = avail.min(need);
                out[written..written + take]
                    .copy_from_slice(&frame.samples[frame.offset..frame.offset + take]);
                frame.offset += take;
                written += take;

                let rendered = frame.start_sample_seq + frame.offset as u64;
                self.shared
                    .rendered_sample_seq
                    .store(rendered, Ordering::SeqCst);

                if frame.offset >= frame.len {
                    self.in_flight = None;
                }
            }
        }

        for s in &mut out[written..] {
            *s = 0.0;
        }
        written
    }

    pub fn is_cutoff_confirmed(&self, turn_gen: u64) -> bool {
        self.shared.cutoff_confirmed_turn_gen.load(Ordering::SeqCst) >= turn_gen
    }

    pub fn rendered_sample_seq(&self) -> u64 {
        self.shared.rendered_sample_seq.load(Ordering::SeqCst)
    }

    pub fn has_pending_samples(&self) -> bool {
        self.in_flight.is_some() || !self.cons.is_empty()
    }
}

/// Converts 24 kHz downlink audio to the output rate and supports mid-turn cutoff.
pub struct DownlinkPipeline {
    producer: DownlinkProducer,
    consumer: DownlinkConsumer,
}

impl DownlinkPipeline {
    pub fn new(input_rate: u32, output_rate: u32, queue_chunks_capacity: usize) -> Self {
        let chunk_size_in = 480; // 20 ms at 24 kHz
        let mut invalid_rates = if input_rate == 0 || output_rate == 0 {
            true
        } else {
            let ratio = f64::from(output_rate) / f64::from(input_rate);
            !(1.0 / 32.0..=32.0).contains(&ratio)
        };
        let resampler = if !invalid_rates && input_rate != output_rate {
            let built =
                DownlinkProducer::try_build_resampler(input_rate, output_rate, chunk_size_in);
            if built.is_none() {
                invalid_rates = true;
            }
            built
        } else {
            None
        };
        let rb = HeapRb::<TaggedFrame>::new(queue_chunks_capacity.max(16));
        let (prod, cons) = rb.split();
        let shared = Arc::new(DownlinkShared {
            min_valid_turn_gen: AtomicU64::new(1),
            cutoff_confirmed_turn_gen: AtomicU64::new(1),
            rendered_sample_seq: AtomicU64::new(0),
        });
        Self {
            producer: DownlinkProducer {
                input_rate,
                output_rate,
                chunk_size_in,
                resampler,
                invalid_rates,
                input_accum: Vec::with_capacity(chunk_size_in * 2),
                input_read_pos: 0,
                has_pushed: false,
                active_turn_gen: 1,
                next_sample_seq: 0,
                prod,
                shared: Arc::clone(&shared),
            },
            consumer: DownlinkConsumer {
                cons,
                in_flight: None,
                shared,
            },
        }
    }

    /// Splits into independent lock-free SPSC producer and consumer halves.
    pub fn split(self) -> (DownlinkProducer, DownlinkConsumer) {
        (self.producer, self.consumer)
    }

    pub fn push_model_audio(&mut self, turn_gen: u64, pcm24k: &[i16]) -> bool {
        self.producer.push_model_audio(turn_gen, pcm24k)
    }

    pub fn abort_turn_and_reset_dsp(&mut self, old_turn_gen: u64, new_turn_gen: u64) {
        self.producer
            .abort_turn_and_reset_dsp(old_turn_gen, new_turn_gen);
    }

    pub fn mark_turn_complete_and_flush(&mut self, turn_gen: u64) -> u64 {
        self.producer.mark_turn_complete_and_flush(turn_gen)
    }

    pub fn consumer_read_frame(&mut self, out: &mut [f32]) -> usize {
        self.consumer.consumer_read_frame(out)
    }

    pub fn is_cutoff_confirmed(&self, turn_gen: u64) -> bool {
        self.consumer.is_cutoff_confirmed(turn_gen)
    }

    pub fn rendered_sample_seq(&self) -> u64 {
        self.consumer.rendered_sample_seq()
    }

    pub fn has_pending_samples(&self) -> bool {
        self.consumer.has_pending_samples()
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

/// Tracks tail playback with a 3 s idle timeout and a 15 s deadline after release.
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
        if now >= self.released_at + TAIL_ABSOLUTE_TIMEOUT {
            return TailEndCheck::AbsoluteTimeoutProtocolError;
        }

        // Wait one hardware period after the callback consumes the last sample.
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

        let anchor = self
            .last_audio_chunk_at
            .map_or(self.released_at, |t| t.max(self.released_at));
        if !has_pending_samples && now >= anchor + TAIL_IDLE_TIMEOUT {
            return TailEndCheck::IdleTimeoutComplete;
        }

        TailEndCheck::Playing
    }
}

const DEFAULT_MAX_BUFFERED_SAMPLES_PER_TURN: usize = 24_000 * 60;
const MAX_TRACKED_FINISHED_TURNS: usize = 1024;

#[derive(Debug, Clone)]
struct QueuedTurnAudio {
    turn_gen: u64,
    completed: bool,
    chunks: VecDeque<Vec<i16>>,
    buffered_samples: usize,
}

/// Plays turns in FIFO order without overlap. Later turns buffer 24 kHz PCM until
/// earlier turns finish. `mark_turn_complete` releases newly eligible batches in order.
/// Safety cutoffs can discard all pending audio with `clear_all`.
#[derive(Debug)]
pub struct OrderedTurnAudioQueue {
    turns: VecDeque<QueuedTurnAudio>,
    finished_turns: HashSet<u64>,
    finished_order: VecDeque<u64>,
    max_buffered_samples_per_turn: usize,
}

impl Default for OrderedTurnAudioQueue {
    fn default() -> Self {
        Self {
            turns: VecDeque::new(),
            finished_turns: HashSet::new(),
            finished_order: VecDeque::new(),
            max_buffered_samples_per_turn: DEFAULT_MAX_BUFFERED_SAMPLES_PER_TURN,
        }
    }
}

impl OrderedTurnAudioQueue {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a queue with an explicit per-turn sample cap to bound memory under bursty turns.
    pub fn with_max_buffered_samples_per_turn(max_buffered_samples_per_turn: usize) -> Self {
        Self {
            max_buffered_samples_per_turn,
            ..Self::default()
        }
    }

    fn record_finished(&mut self, turn_gen: u64) {
        if self.finished_turns.insert(turn_gen) {
            self.finished_order.push_back(turn_gen);
            while self.finished_order.len() > MAX_TRACKED_FINISHED_TURNS {
                if let Some(evicted) = self.finished_order.pop_front() {
                    self.finished_turns.remove(&evicted);
                }
            }
        }
    }

    fn release_ready_front(&mut self) -> Vec<(u64, Vec<Vec<i16>>)> {
        let mut released = Vec::new();
        while let Some(front) = self.turns.front_mut() {
            if !front.chunks.is_empty() {
                let drained: Vec<Vec<i16>> = front.chunks.drain(..).collect();
                front.buffered_samples = 0;
                released.push((front.turn_gen, drained));
            }
            if front.completed {
                let done_turn = front.turn_gen;
                self.turns.pop_front();
                self.record_finished(done_turn);
            } else {
                break;
            }
        }
        released
    }

    /// Registers a turn in FIFO playback order (idempotent if already queued; ignored if already
    /// completed or cancelled).
    pub fn enqueue_turn(&mut self, turn_gen: u64) {
        if self.finished_turns.contains(&turn_gen)
            || self.turns.iter().any(|t| t.turn_gen == turn_gen)
        {
            return;
        }
        self.turns.push_back(QueuedTurnAudio {
            turn_gen,
            completed: false,
            chunks: VecDeque::new(),
            buffered_samples: 0,
        });
    }

    /// Pushes a 24 kHz mono PCM chunk for `turn_gen`.
    /// - Late chunks for already-completed/cancelled turns are ignored so they never deadlock the queue.
    /// - If `turn_gen` is currently the head turn, returns the chunk immediately for playback.
    /// - Otherwise, buffers it in turn order (up to `max_buffered_samples_per_turn`).
    pub fn push_audio(&mut self, turn_gen: u64, pcm24k: Vec<i16>) -> Vec<Vec<i16>> {
        if pcm24k.is_empty() || self.finished_turns.contains(&turn_gen) {
            return Vec::new();
        }
        if !self.turns.iter().any(|t| t.turn_gen == turn_gen) {
            self.enqueue_turn(turn_gen);
        }
        if self.turns.front().is_some_and(|t| t.turn_gen == turn_gen) {
            return vec![pcm24k];
        }
        if let Some(slot) = self.turns.iter_mut().find(|t| t.turn_gen == turn_gen) {
            if slot.completed {
                return Vec::new();
            }
            let remaining = self
                .max_buffered_samples_per_turn
                .saturating_sub(slot.buffered_samples);
            if remaining == 0 {
                return Vec::new();
            }
            let bounded = if pcm24k.len() > remaining {
                pcm24k[..remaining].to_vec()
            } else {
                pcm24k
            };
            slot.buffered_samples = slot.buffered_samples.saturating_add(bounded.len());
            slot.chunks.push_back(bounded);
        }
        Vec::new()
    }

    /// Marks `turn_gen` complete (all server audio received for this turn).
    /// Records `turn_gen` as finished even if unseen, preventing late chunks from creating a
    /// zombie turn that deadlocks subsequent turns. Returns newly-unblocked `(turn_gen, chunks)`
    /// batches in strict FIFO order.
    pub fn mark_turn_complete(&mut self, turn_gen: u64) -> Vec<(u64, Vec<Vec<i16>>)> {
        self.record_finished(turn_gen);
        if let Some(slot) = self.turns.iter_mut().find(|t| t.turn_gen == turn_gen) {
            slot.completed = true;
        }
        self.release_ready_front()
    }

    /// Cancels a single turn (e.g., silent discard or disconnected turn) without disturbing
    /// earlier active playback, and promotes subsequent ready chunks if it was at the head.
    pub fn cancel_turn(&mut self, turn_gen: u64) -> Vec<(u64, Vec<Vec<i16>>)> {
        self.record_finished(turn_gen);
        if let Some(pos) = self.turns.iter().position(|t| t.turn_gen == turn_gen) {
            self.turns.remove(pos);
        }
        self.release_ready_front()
    }

    /// Discards all queued audio and marks cleared turns finished so late packets cannot reopen them.
    pub fn clear_all(&mut self) {
        while let Some(t) = self.turns.pop_front() {
            self.record_finished(t.turn_gen);
        }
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

#[derive(Debug, PartialEq, Eq)]
pub enum QueuePushResult {
    Ready(Vec<Vec<i16>>),
    Buffered,
    Full(Vec<i16>),
    Ignored,
}
impl OrderedTurnAudioQueue {
    pub fn try_push_audio(&mut self, turn_gen: u64, pcm24k: Vec<i16>) -> QueuePushResult {
        if pcm24k.is_empty() || self.finished_turns.contains(&turn_gen) {
            return QueuePushResult::Ignored;
        }
        self.enqueue_turn(turn_gen);
        let Some((index, turn)) = self
            .turns
            .iter_mut()
            .enumerate()
            .find(|(_, t)| t.turn_gen == turn_gen)
        else {
            return QueuePushResult::Ignored;
        };
        if turn.completed {
            return QueuePushResult::Ignored;
        }
        if index == 0 {
            return QueuePushResult::Ready(vec![pcm24k]);
        }
        if pcm24k.len()
            > self
                .max_buffered_samples_per_turn
                .saturating_sub(turn.buffered_samples)
        {
            return QueuePushResult::Full(pcm24k);
        }
        turn.buffered_samples += pcm24k.len();
        turn.chunks.push_back(pcm24k);
        QueuePushResult::Buffered
    }
}

/// [TC-AUD-106]
#[test]
fn tagged_follower_returns_entire_overflow_chunk() {
    use QueuePushResult::{Buffered, Full, Ignored, Ready};
    let mut q = OrderedTurnAudioQueue::with_max_buffered_samples_per_turn(3);
    assert_eq!(q.try_push_audio(0, vec![1]), Ready(vec![vec![1]]));
    assert_eq!(q.try_push_audio(1, vec![2]), Buffered);
    assert_eq!(q.try_push_audio(1, vec![3, 4, 5]), Full(vec![3, 4, 5]));
    assert_eq!(q.try_push_audio(1, vec![3, 4]), Buffered);
    assert_eq!(q.try_push_audio(1, vec![5]), Full(vec![5]));
    assert_eq!(q.try_push_audio(1, vec![]), Ignored);
    q.mark_turn_complete(1);
    assert_eq!(q.try_push_audio(1, vec![6]), Ignored);
    assert_eq!(
        q.mark_turn_complete(0),
        vec![(1, vec![vec![2], vec![3, 4]])]
    );
    assert_eq!(q.try_push_audio(0, vec![7]), Ignored);
}
