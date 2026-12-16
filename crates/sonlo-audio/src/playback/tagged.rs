use std::sync::Arc;
pub const PLAYBACK_BLOCK_SAMPLES: usize = 512;
pub const MAX_PLAYBACK_CANCEL_SLOTS: usize = 32;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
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
#[derive(Default)]
pub struct PlaybackCancelTable;
impl PlaybackCancelTable {
    pub fn new() -> Self {
        Self
    }
    pub fn allocate_slot(&self, _turn_gen: u64) -> PlaybackTag {
        PlaybackTag::default()
    }
    pub fn untagged_tag(&self) -> PlaybackTag {
        PlaybackTag::default()
    }
    pub fn cancel_tag(&self, _tag: PlaybackTag) {}
    pub fn advance_epoch(&self) -> u64 {
        0
    }
    pub fn is_live(&self, _tag: PlaybackTag) -> bool {
        false
    }
}
pub struct TaggedPlaybackConsumer;
impl TaggedPlaybackConsumer {
    pub fn new(_cons: ringbuf::HeapCons<PlaybackBlock>, _table: Arc<PlaybackCancelTable>) -> Self {
        Self
    }
    pub fn sync_epoch(&mut self) -> bool {
        false
    }
    pub fn available_live_samples(&mut self, _cap: usize) -> usize {
        0
    }
    pub fn try_pop_live_sample(&mut self) -> Option<f32> {
        None
    }
    pub fn is_empty_live(&mut self) -> bool {
        true
    }
}
pub fn push_tagged_slice(
    _prod: &mut ringbuf::HeapProd<PlaybackBlock>,
    _table: &PlaybackCancelTable,
    _tag: PlaybackTag,
    _samples: &[f32],
) -> (usize, PushOutcome) {
    (0, PushOutcome::Stale)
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
        let (p, c) = HeapRb::new(cap).split();
        let consumer = TaggedPlaybackConsumer::new(c, Arc::clone(&table));
        (table, p, consumer)
    }
    /// [TC-AUD-101]
    #[test]
    fn tagged_cancel_preserves_neighbor_samples() {
        let (t, mut p, mut c) = ring(8);
        let [a, b, d] = [0, 1, 2].map(|id| t.allocate_slot(id));
        for (tag, data) in [
            (a, &[0.1, 0.2, 0.3][..]),
            (b, &[0.4; 777]),
            (d, &[0.5, 0.6]),
        ] {
            assert_eq!(
                push_tagged_slice(&mut p, &t, tag, data),
                (data.len(), PushOutcome::Accepted)
            );
        }
        assert_eq!(c.try_pop_live_sample(), Some(0.1));
        t.cancel_tag(b);
        assert_eq!(
            push_tagged_slice(&mut p, &t, b, &[0.7]),
            (0, PushOutcome::Stale)
        );
        assert_eq!(
            std::iter::from_fn(|| c.try_pop_live_sample()).collect::<Vec<_>>(),
            [0.2, 0.3, 0.5, 0.6]
        );
    }
    /// [TC-AUD-102]
    #[test]
    fn tagged_cancel_excludes_stale_jitter_and_cursor() {
        let (t, mut p, mut c) = ring(6);
        let [a, b, d] = [0, 1, 2].map(|id| t.allocate_slot(id));
        for tag in [a, b, d] {
            push_tagged_slice(&mut p, &t, tag, &[0.5; 3]);
        }
        t.cancel_tag(b);
        let mut gate = JitterPlaybackGate::with_thresholds(7, 4);
        assert_eq!(c.available_live_samples(7), 6);
        assert_eq!(
            gate.should_play(c.available_live_samples(7), false),
            (false, false)
        );
        assert_eq!(
            gate.should_play(c.available_live_samples(7), true),
            (true, false)
        );
        assert_eq!(c.try_pop_live_sample(), Some(0.5));
        t.cancel_tag(a);
        assert_eq!(c.available_live_samples(7), 3);
        assert_eq!(c.available_live_samples(1), 1);
    }
    /// [TC-AUD-103]
    #[test]
    fn tagged_reuse_rejects_old_generation() {
        let (t, mut p, mut c) = ring(3);
        let old = t.allocate_slot(0);
        assert_ne!(old.slot, 0);
        assert_ne!(old.generation, 0);
        push_tagged_slice(&mut p, &t, old, &[0.1]);
        for id in 1..31 {
            assert_ne!(t.allocate_slot(id).slot, old.slot);
        }
        let new = t.allocate_slot(31);
        assert_eq!(old.slot, new.slot);
        assert!(new.generation > old.generation);
        t.cancel_tag(old);
        assert!(!t.is_live(old));
        push_tagged_slice(&mut p, &t, new, &[0.2]);
        assert_eq!(c.try_pop_live_sample(), Some(0.2));
        assert!(c.is_empty_live());
    }
    /// [TC-AUD-104]
    #[test]
    fn tagged_epoch_discards_old_turns_before_new_audio() {
        let (t, mut p, mut c) = ring(4);
        for tag in [t.allocate_slot(0), t.allocate_slot(1), t.untagged_tag()] {
            push_tagged_slice(&mut p, &t, tag, &[0.1; 3]);
        }
        assert_eq!(c.try_pop_live_sample(), Some(0.1));
        t.advance_epoch();
        push_tagged_slice(&mut p, &t, t.untagged_tag(), &[0.8]);
        assert!(c.sync_epoch());
        assert!(!c.sync_epoch());
        assert_eq!(c.try_pop_live_sample(), Some(0.8));
        assert!(c.is_empty_live());
    }
    /// [TC-AUD-105]
    #[test]
    fn tagged_full_accepts_only_whole_chunks() {
        let (t, mut p, mut c) = ring(2);
        let tag = t.untagged_tag();
        assert_eq!(
            push_tagged_slice(&mut p, &t, tag, &[0.1; 1025]),
            (0, PushOutcome::Full)
        );
        assert!(c.is_empty_live());
        assert_eq!(
            push_tagged_slice(&mut p, &t, tag, &[0.2; 1024]),
            (1024, PushOutcome::Accepted)
        );
        assert_eq!(c.available_live_samples(1025), 1024);
    }
}
