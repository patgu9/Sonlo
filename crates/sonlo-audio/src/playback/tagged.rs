use ringbuf::traits::{Consumer, Observer, Producer, Split};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use std::sync::Arc;

pub const PLAYBACK_BLOCK_SAMPLES: usize = 512;
pub const MAX_PLAYBACK_CANCEL_SLOTS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PlaybackTag {
    pub epoch: u64,
    pub turn_gen: u64,
    pub slot: u16,
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    Accepted,
    Full,
    Stale,
}

#[derive(Clone, Copy)]
pub struct PlaybackBlock {
    pub tag: PlaybackTag,
    pub len: u16,
    pub samples: [f32; PLAYBACK_BLOCK_SAMPLES],
}

// Both hardware routes accept up to 384 kHz and buffer 24 seconds.
const MAX_SCAN: usize = (384_000usize * 24).div_ceil(PLAYBACK_BLOCK_SAMPLES);

pub struct PlaybackCancelTable {
    generations: [AtomicU64; MAX_PLAYBACK_CANCEL_SLOTS],
    flush_epoch: AtomicU64,
    next: AtomicUsize,
    pending: AtomicUsize,
}

impl Default for PlaybackCancelTable {
    fn default() -> Self {
        Self::new()
    }
}

impl PlaybackCancelTable {
    pub fn new() -> Self {
        Self {
            generations: std::array::from_fn(|_| AtomicU64::new(1)),
            flush_epoch: AtomicU64::new(0),
            next: AtomicUsize::new(0),
            pending: AtomicUsize::new(0),
        }
    }

    pub fn epoch(&self) -> u64 {
        self.flush_epoch.load(Ordering::Acquire)
    }

    pub fn advance_epoch(&self) -> u64 {
        self.flush_epoch.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn allocate_slot(&self, turn_gen: u64) -> PlaybackTag {
        let epoch = self.epoch();
        let slot = 1 + self.next.fetch_add(1, Ordering::Relaxed) % (MAX_PLAYBACK_CANCEL_SLOTS - 1);
        let generation = self.generations[slot].fetch_add(1, Ordering::AcqRel) + 1;
        PlaybackTag {
            epoch,
            turn_gen,
            slot: slot as u16,
            generation,
        }
    }

    pub fn untagged_tag(&self) -> PlaybackTag {
        PlaybackTag {
            epoch: self.epoch(),
            turn_gen: 0,
            slot: 0,
            generation: self.generations[0].load(Ordering::Acquire),
        }
    }

    pub fn cancel_tag(&self, tag: PlaybackTag) {
        if tag.epoch == self.epoch() {
            if let Some(slot) = self.generations.get(usize::from(tag.slot)) {
                let _ = slot.compare_exchange(
                    tag.generation,
                    tag.generation.wrapping_add(1),
                    Ordering::AcqRel,
                    Ordering::Acquire,
                );
            }
        }
    }

    pub fn is_live(&self, tag: PlaybackTag) -> bool {
        tag.epoch == self.epoch()
            && self
                .generations
                .get(usize::from(tag.slot))
                .is_some_and(|g| g.load(Ordering::Acquire) == tag.generation)
    }
    pub(crate) fn pending_samples(&self) -> usize {
        self.pending.load(Ordering::Acquire)
    }
}

pub(crate) fn output_ring(
    rate: u32,
) -> (
    ringbuf::HeapProd<PlaybackBlock>,
    ringbuf::HeapCons<PlaybackBlock>,
) {
    ringbuf::HeapRb::new((rate as usize * 24).div_ceil(PLAYBACK_BLOCK_SAMPLES)).split()
}

pub fn push_tagged_slice(
    prod: &mut ringbuf::HeapProd<PlaybackBlock>,
    table: &PlaybackCancelTable,
    tag: PlaybackTag,
    samples: &[f32],
) -> (usize, PushOutcome) {
    if !table.is_live(tag) {
        return (0, PushOutcome::Stale);
    }
    let chunks = samples.chunks(PLAYBACK_BLOCK_SAMPLES);
    if chunks.len() > prod.vacant_len() {
        return (0, PushOutcome::Full);
    }
    // SPSC vacancy cannot shrink before push_iter publishes the entire batch.
    table.pending.fetch_add(samples.len(), Ordering::Release);
    prod.push_iter(chunks.map(|chunk| {
        let mut block = PlaybackBlock {
            tag,
            len: chunk.len() as u16,
            samples: [0.; PLAYBACK_BLOCK_SAMPLES],
        };
        block.samples[..chunk.len()].copy_from_slice(chunk);
        block
    }));
    (samples.len(), PushOutcome::Accepted)
}

pub struct TaggedPlaybackConsumer {
    cons: ringbuf::HeapCons<PlaybackBlock>,
    table: Arc<PlaybackCancelTable>,
    current: Option<PlaybackBlock>,
    pos: usize,
    seen_epoch: u64,
}

impl TaggedPlaybackConsumer {
    pub fn new(cons: ringbuf::HeapCons<PlaybackBlock>, table: Arc<PlaybackCancelTable>) -> Self {
        let seen_epoch = table.epoch();
        Self {
            cons,
            table,
            current: None,
            pos: 0,
            seen_epoch,
        }
    }

    pub fn sync_epoch(&mut self) -> bool {
        let epoch = self.table.epoch();
        if self.seen_epoch == epoch {
            return false;
        }
        self.seen_epoch = epoch;
        // A producer can already have published the next epoch before this callback.
        self.drop_stale();
        true
    }
    fn drop_stale(&mut self) {
        let mut dropped = 0;
        if let Some(block) = &self.current {
            if !self.table.is_live(block.tag) {
                dropped = usize::from(block.len) - self.pos;
                self.current = None;
                self.pos = 0;
            }
        }
        let mut skip = 0;
        for block in self.cons.iter().take(MAX_SCAN) {
            if self.table.is_live(block.tag) {
                break;
            }
            dropped += usize::from(block.len);
            skip += 1;
        }
        if skip > 0 {
            self.cons.skip(skip);
        }
        if dropped > 0 {
            self.table.pending.fetch_sub(dropped, Ordering::Release);
        }
    }

    pub fn available_live_samples(&mut self, cap: usize) -> usize {
        self.drop_stale();
        let mut n = self
            .current
            .as_ref()
            .map_or(0, |b| usize::from(b.len) - self.pos);
        for block in self.cons.iter().take(MAX_SCAN) {
            if n >= cap {
                break;
            }
            if self.table.is_live(block.tag) {
                n += usize::from(block.len);
            }
        }
        n.min(cap)
    }

    pub fn is_empty_live(&mut self) -> bool {
        self.available_live_samples(1) == 0
    }

    pub fn try_pop_live_sample(&mut self) -> Option<f32> {
        if self
            .current
            .as_ref()
            .is_none_or(|b| !self.table.is_live(b.tag))
        {
            self.drop_stale();
            self.current = self.cons.try_pop();
            self.pos = 0;
        }
        let b = self.current.as_ref()?;
        if !self.table.is_live(b.tag) {
            return None;
        }
        let sample = b.samples[self.pos];
        self.pos += 1;
        if self.pos == usize::from(b.len) {
            self.current = None;
        }
        self.table.pending.fetch_sub(1, Ordering::Release);
        Some(sample)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::playback::JitterPlaybackGate;
    use ringbuf::{traits::Split, HeapRb};
    fn ring(
        cap: usize,
    ) -> (
        Arc<PlaybackCancelTable>,
        ringbuf::HeapProd<PlaybackBlock>,
        TaggedPlaybackConsumer,
    ) {
        let table = Arc::new(PlaybackCancelTable::new());
        let (producer, consumer) = HeapRb::new(cap).split();
        let consumer = TaggedPlaybackConsumer::new(consumer, Arc::clone(&table));
        (table, producer, consumer)
    }
    /// [TC-AUD-101]
    #[test]
    fn tagged_cancel_preserves_neighbor_samples() {
        let (table, mut producer, mut consumer) = ring(8);
        let [a, b, d] = [0, 1, 2].map(|id| table.allocate_slot(id));
        for (tag, data) in [
            (a, &[0.1, 0.2, 0.3][..]),
            (b, &[0.4; 777]),
            (d, &[0.5, 0.6]),
        ] {
            assert_eq!(
                push_tagged_slice(&mut producer, &table, tag, data),
                (data.len(), PushOutcome::Accepted)
            );
        }
        assert_eq!(consumer.try_pop_live_sample(), Some(0.1));
        table.cancel_tag(b);
        assert_eq!(
            push_tagged_slice(&mut producer, &table, b, &[0.7]),
            (0, PushOutcome::Stale)
        );
        assert_eq!(
            std::iter::from_fn(|| consumer.try_pop_live_sample()).collect::<Vec<_>>(),
            [0.2, 0.3, 0.5, 0.6]
        );
    }
    /// [TC-AUD-102]
    #[test]
    fn tagged_cancel_excludes_stale_jitter_and_cursor() {
        let (table, mut producer, mut consumer) = ring(6);
        let [a, b, d] = [0, 1, 2].map(|id| table.allocate_slot(id));
        for tag in [a, b, d] {
            push_tagged_slice(&mut producer, &table, tag, &[0.5; 3]);
        }
        table.cancel_tag(b);
        let mut gate = JitterPlaybackGate::with_thresholds(7, 4);
        assert_eq!(consumer.available_live_samples(7), 6);
        assert_eq!(
            gate.should_play(consumer.available_live_samples(7), false),
            (false, false)
        );
        assert_eq!(
            gate.should_play(consumer.available_live_samples(7), true),
            (true, false)
        );
        assert_eq!(consumer.try_pop_live_sample(), Some(0.5));
        table.cancel_tag(a);
        assert_eq!(consumer.available_live_samples(7), 3);
        assert_eq!(consumer.available_live_samples(1), 1);
    }
    /// [TC-AUD-103]
    #[test]
    fn tagged_reuse_rejects_old_generation() {
        let (table, mut producer, mut consumer) = ring(3);
        let old = table.allocate_slot(0);
        assert_ne!(old.slot, 0);
        assert_ne!(old.generation, 0);
        push_tagged_slice(&mut producer, &table, old, &[0.1]);
        for id in 1..31 {
            assert_ne!(table.allocate_slot(id).slot, old.slot);
        }
        let new = table.allocate_slot(31);
        assert_eq!(old.slot, new.slot);
        assert!(new.generation > old.generation);
        table.cancel_tag(old);
        assert!(!table.is_live(old));
        push_tagged_slice(&mut producer, &table, new, &[0.2]);
        assert_eq!(consumer.try_pop_live_sample(), Some(0.2));
        assert!(consumer.is_empty_live());
    }
    /// [TC-AUD-104]
    #[test]
    fn tagged_epoch_discards_old_turns_before_new_audio() {
        let (table, mut producer, mut consumer) = ring(4);
        for tag in [
            table.allocate_slot(0),
            table.allocate_slot(1),
            table.untagged_tag(),
        ] {
            push_tagged_slice(&mut producer, &table, tag, &[0.1; 3]);
        }
        assert_eq!(consumer.try_pop_live_sample(), Some(0.1));
        table.advance_epoch();
        push_tagged_slice(&mut producer, &table, table.untagged_tag(), &[0.8]);
        assert!(consumer.sync_epoch());
        assert!(!consumer.sync_epoch());
        assert_eq!(consumer.try_pop_live_sample(), Some(0.8));
        assert!(consumer.is_empty_live());
    }
    /// [TC-AUD-105]
    #[test]
    fn tagged_full_accepts_only_whole_chunks() {
        let (table, mut producer, mut consumer) = ring(2);
        let tag = table.untagged_tag();
        assert_eq!(
            push_tagged_slice(&mut producer, &table, tag, &[0.1; 1025]),
            (0, PushOutcome::Full)
        );
        assert!(consumer.is_empty_live());
        assert_eq!(
            push_tagged_slice(&mut producer, &table, tag, &[0.2; 1024]),
            (1024, PushOutcome::Accepted)
        );
        assert_eq!(consumer.available_live_samples(1025), 1024);
    }
}
