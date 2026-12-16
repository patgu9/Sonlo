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
