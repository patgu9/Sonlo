//! In-memory real-time transcript stream with `clear_gen` watermark barrier & delta sequencing (TR14 / TR25).

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const PASSTHROUGH_MARKER_TEXT: &str = "原声直通，未翻译";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TranscriptEntryKind {
    Translation {
        source_text: String,
        target_text: String,
        source_language_code: Option<String>,
        target_language_code: Option<String>,
        source_finished: bool,
        target_finished: bool,
    },
    PassthroughUntranslated,
}

impl std::fmt::Debug for TranscriptEntryKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Translation {
                source_text,
                target_text,
                source_language_code,
                target_language_code,
                source_finished,
                target_finished,
            } => f
                .debug_struct("Translation")
                .field(
                    "source_text",
                    &format_args!("<redacted len={}>", source_text.len()),
                )
                .field(
                    "target_text",
                    &format_args!("<redacted len={}>", target_text.len()),
                )
                .field("source_language_code", source_language_code)
                .field("target_language_code", target_language_code)
                .field("source_finished", source_finished)
                .field("target_finished", target_finished)
                .finish(),
            Self::PassthroughUntranslated => f.write_str("PassthroughUntranslated"),
        }
    }
}

/// Merges an incoming transcription `text` fragment into `dst` while enforcing `finished`
/// idempotency and preventing duplicate concatenation of cumulative final summaries (P0-B / F4-AC1).
///
/// Returns `true` if `dst` or `*channel_finished` changed.
pub fn merge_transcription_fragment(
    dst: &mut String,
    channel_finished: &mut bool,
    text: &str,
    finished: bool,
) -> bool {
    if *channel_finished {
        return false;
    }

    let mut changed = false;
    if !text.is_empty() {
        if dst.is_empty() {
            dst.push_str(text);
            changed = true;
        } else if finished {
            let dst_trimmed = dst.trim();
            let text_trimmed = text.trim();
            if text_trimmed.is_empty() {
                // Empty/whitespace-only final marker: keep accumulated text.
            } else if text_trimmed == dst_trimmed {
                if dst != text_trimmed {
                    dst.clear();
                    dst.push_str(text_trimmed);
                    changed = true;
                }
            } else if text_trimmed.starts_with(dst_trimmed) {
                dst.clear();
                dst.push_str(text_trimmed);
                changed = true;
            } else {
                append_fragment_with_spacing(dst, text);
                changed = true;
            }
        } else {
            append_fragment_with_spacing(dst, text);
            changed = true;
        }
    }

    if finished && !*channel_finished {
        *channel_finished = true;
        changed = true;
    }

    changed
}

fn append_fragment_with_spacing(dst: &mut String, text: &str) {
    if !dst.is_empty() && !dst.ends_with(' ') && !text.starts_with(' ') {
        // Keep CJK compact; add space only between ASCII alphanumeric words
        let needs_space = dst
            .chars()
            .last()
            .is_some_and(|c| c.is_ascii_alphanumeric())
            && text
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric());
        if needs_space {
            dst.push(' ');
        }
    }
    dst.push_str(text);
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptEntry {
    pub entry_id: u64,
    pub conn_gen: u64,
    pub turn_gen: u64,
    pub clear_gen: u64,
    pub kind: TranscriptEntryKind,
    pub finalized: bool,
}

impl std::fmt::Debug for TranscriptEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranscriptEntry")
            .field("entry_id", &self.entry_id)
            .field("conn_gen", &self.conn_gen)
            .field("turn_gen", &self.turn_gen)
            .field("clear_gen", &self.clear_gen)
            .field("kind", &self.kind)
            .field("finalized", &self.finalized)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TranscriptDeltaOp {
    Appended(TranscriptEntry),
    Updated(TranscriptEntry),
    Finalized { entry_id: u64 },
    Cleared,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptDelta {
    pub seq: u64,
    pub clear_gen: u64,
    pub op: TranscriptDeltaOp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptSnapshot {
    pub snapshot_seq: u64,
    pub clear_gen: u64,
    pub entries: Vec<TranscriptEntry>,
}

/// Owns the in-memory transcript entries and enforces TR14 & TR25 invariants.
#[derive(Debug, Default)]
pub struct TranscriptStore {
    next_seq: u64,
    next_entry_id: u64,
    clear_gen: u64,
    /// Per-`(conn_gen, turn_gen)` TR25 anti-resurrection watermarks.
    /// - `Some(wm)`: only fragments with reliable `audio_offset_ms >= wm` may create a post-clear entry.
    /// - `None`: fail-closed — no fragments from this cleared turn may resurrect an entry.
    cleared_turn_watermarks: HashMap<(u64, u64), Option<u64>>,
    passthrough_marked_turns: HashSet<u64>,
    entries: Vec<TranscriptEntry>,
}

impl TranscriptStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear_gen(&self) -> u64 {
        self.clear_gen
    }

    pub fn current_seq(&self) -> u64 {
        self.next_seq
    }

    pub fn snapshot(&self) -> TranscriptSnapshot {
        TranscriptSnapshot {
            snapshot_seq: self.next_seq,
            clear_gen: self.clear_gen,
            entries: self.entries.clone(),
        }
    }

    /// Clears all entries, advances `clear_gen`, records per-turn anti-resurrection watermarks,
    /// and marks any currently active `(conn_gen, turn_gen)` entries as cleared (TR25).
    pub fn clear(
        &mut self,
        active_turn: Option<(u64, u64)>,
        current_turn_input_watermark_ms: Option<u64>,
    ) -> TranscriptDelta {
        let active_slice = active_turn.into_iter().collect::<Vec<_>>();
        self.clear_with_turns(&active_slice, &[], current_turn_input_watermark_ms)
    }

    /// Clears all entries while registering both the primary active turn(s) (using
    /// `current_turn_input_watermark_ms`) and any background/draining or already-finalized turns
    /// (which always receive fail-closed `None` watermarks so late packets cannot resurrect them).
    pub fn clear_with_turns(
        &mut self,
        active_turns: &[(u64, u64)],
        closed_turns: &[(u64, u64)],
        current_turn_input_watermark_ms: Option<u64>,
    ) -> TranscriptDelta {
        self.clear_gen += 1;

        for e in &self.entries {
            let key = (e.conn_gen, e.turn_gen);
            let wm = if e.finalized {
                None
            } else {
                current_turn_input_watermark_ms
            };
            Self::record_watermark(&mut self.cleared_turn_watermarks, key, wm);
        }
        for &key in active_turns {
            Self::record_watermark(
                &mut self.cleared_turn_watermarks,
                key,
                current_turn_input_watermark_ms,
            );
        }
        for &key in closed_turns {
            Self::record_watermark(&mut self.cleared_turn_watermarks, key, None);
        }

        self.entries.clear();
        self.emit(TranscriptDeltaOp::Cleared)
    }

    fn record_watermark(
        map: &mut HashMap<(u64, u64), Option<u64>>,
        key: (u64, u64),
        new_wm: Option<u64>,
    ) {
        map.entry(key)
            .and_modify(|existing| {
                *existing = match (*existing, new_wm) {
                    // Fail-closed: once cleared with no watermark (or finalized), never relax it.
                    (None, _) | (_, None) => None,
                    (Some(old), Some(new)) => Some(old.max(new)),
                };
            })
            .or_insert(new_wm);
    }

    /// Upserts a source or target transcription fragment with TR25 anti-resurrection protection
    /// and P0-B `language_code` / `finished` metadata handling.
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_translation_fragment(
        &mut self,
        conn_gen: u64,
        turn_gen: u64,
        audio_offset_ms: Option<u64>,
        is_input: bool,
        text: &str,
        language_code: Option<&str>,
        finished: bool,
    ) -> Option<TranscriptDelta> {
        let normalized_lang = language_code.map(str::trim).filter(|s| !s.is_empty());
        if text.is_empty() && !finished && normalized_lang.is_none() {
            return None;
        }

        let key = (conn_gen, turn_gen);
        if let Some(&turn_watermark) = self.cleared_turn_watermarks.get(&key) {
            match (audio_offset_ms, turn_watermark) {
                // Reliable offset AT/AFTER this turn's watermark -> allow new entry under current clear_gen.
                (Some(offset), Some(watermark)) if offset >= watermark => {}
                // Offset before watermark, missing offset, or fail-closed None watermark -> drop (TR25).
                _ => return None,
            }
        }

        // Find an active (non-finalized) entry belonging to (conn_gen, turn_gen, current clear_gen)
        if let Some(entry) = self.entries.iter_mut().rev().find(|e| {
            e.conn_gen == conn_gen
                && e.turn_gen == turn_gen
                && e.clear_gen == self.clear_gen
                && !e.finalized
                && matches!(e.kind, TranscriptEntryKind::Translation { .. })
        }) {
            let mut changed = false;
            if let TranscriptEntryKind::Translation {
                source_text,
                target_text,
                source_language_code,
                target_language_code,
                source_finished,
                target_finished,
            } = &mut entry.kind
            {
                let (dst, lang_slot, fin_slot) = if is_input {
                    (source_text, source_language_code, &mut *source_finished)
                } else {
                    (target_text, target_language_code, &mut *target_finished)
                };
                if merge_transcription_fragment(dst, fin_slot, text, finished) {
                    changed = true;
                }
                if let Some(lang) = normalized_lang {
                    if lang_slot.as_deref() != Some(lang) {
                        *lang_slot = Some(lang.to_string());
                        changed = true;
                    }
                }
                if *source_finished && *target_finished && !entry.finalized {
                    entry.finalized = true;
                    changed = true;
                }
            }
            if !changed {
                return None;
            }
            let updated = entry.clone();
            return Some(self.emit(TranscriptDeltaOp::Updated(updated)));
        }

        // Do not open a duplicate entry if this turn already finalized under the current clear_gen.
        if self.entries.iter().rev().any(|e| {
            e.conn_gen == conn_gen
                && e.turn_gen == turn_gen
                && e.clear_gen == self.clear_gen
                && e.finalized
                && matches!(e.kind, TranscriptEntryKind::Translation { .. })
        }) {
            return None;
        }

        // Never create a blank ghost row from an empty-text finish/language-only marker.
        if text.is_empty() {
            return None;
        }

        self.next_entry_id += 1;
        let entry = TranscriptEntry {
            entry_id: self.next_entry_id,
            conn_gen,
            turn_gen,
            clear_gen: self.clear_gen,
            kind: TranscriptEntryKind::Translation {
                source_text: if is_input {
                    text.to_string()
                } else {
                    String::new()
                },
                target_text: if is_input {
                    String::new()
                } else {
                    text.to_string()
                },
                source_language_code: if is_input {
                    normalized_lang.map(str::to_string)
                } else {
                    None
                },
                target_language_code: if is_input {
                    None
                } else {
                    normalized_lang.map(str::to_string)
                },
                source_finished: is_input && finished,
                target_finished: !is_input && finished,
            },
            finalized: false,
        };
        self.entries.push(entry.clone());
        Some(self.emit(TranscriptDeltaOp::Appended(entry)))
    }

    /// Appends a single `PassthroughUntranslated` marker upon the first non-zero passthrough
    /// output sample of a turn (F4-AC1 / TR14). Never duplicates within the same turn.
    pub fn mark_passthrough_first_nonzero_sample(
        &mut self,
        turn_gen: u64,
    ) -> Option<TranscriptDelta> {
        if !self.passthrough_marked_turns.insert(turn_gen) {
            return None;
        }
        self.next_entry_id += 1;
        let entry = TranscriptEntry {
            entry_id: self.next_entry_id,
            conn_gen: 0,
            turn_gen,
            clear_gen: self.clear_gen,
            kind: TranscriptEntryKind::PassthroughUntranslated,
            finalized: false,
        };
        self.entries.push(entry.clone());
        Some(self.emit(TranscriptDeltaOp::Appended(entry)))
    }

    /// Marks the active entry for `turn_gen` finalized (on release, force-release, disconnect, stop).
    pub fn finalize_turn(&mut self, turn_gen: u64) -> Option<TranscriptDelta> {
        let entry_id = self
            .entries
            .iter_mut()
            .rev()
            .find(|e| e.turn_gen == turn_gen && !e.finalized)
            .map(|e| {
                e.finalized = true;
                e.entry_id
            })?;
        Some(self.emit(TranscriptDeltaOp::Finalized { entry_id }))
    }

    fn emit(&mut self, op: TranscriptDeltaOp) -> TranscriptDelta {
        self.next_seq += 1;
        TranscriptDelta {
            seq: self.next_seq,
            clear_gen: self.clear_gen,
            op,
        }
    }
}

/// Returned when a transcript delta sequence gap is detected (consumer must resync via snapshot).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SequenceGapError {
    pub expected: u64,
    pub got: u64,
}

/// Consumer-side sequence gap detector that triggers atomic snapshot resync (TR25).
#[derive(Debug, Default)]
pub struct TranscriptConsumerTracker {
    last_seq: u64,
    clear_gen: u64,
    entries: Vec<TranscriptEntry>,
}

impl TranscriptConsumerTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies an incoming delta. Returns `Err(SequenceGapError)` if a sequence gap is detected
    /// so the consumer immediately fetches `get_transcript_snapshot()` and calls `apply_snapshot()`.
    pub fn apply_delta(&mut self, delta: TranscriptDelta) -> Result<(), SequenceGapError> {
        let expected = self.last_seq + 1;
        if delta.seq != expected {
            return Err(SequenceGapError {
                expected,
                got: delta.seq,
            });
        }
        self.last_seq = delta.seq;
        self.clear_gen = delta.clear_gen;
        match delta.op {
            TranscriptDeltaOp::Appended(e) => self.entries.push(e),
            TranscriptDeltaOp::Updated(e) => {
                if let Some(slot) = self.entries.iter_mut().find(|x| x.entry_id == e.entry_id) {
                    *slot = e;
                } else {
                    self.entries.push(e);
                }
            }
            TranscriptDeltaOp::Finalized { entry_id } => {
                if let Some(slot) = self.entries.iter_mut().find(|x| x.entry_id == entry_id) {
                    slot.finalized = true;
                }
            }
            TranscriptDeltaOp::Cleared => self.entries.clear(),
        }
        Ok(())
    }

    pub fn apply_snapshot(&mut self, snap: TranscriptSnapshot) {
        self.last_seq = snap.snapshot_seq;
        self.clear_gen = snap.clear_gen;
        self.entries = snap.entries;
    }

    pub fn entries(&self) -> &[TranscriptEntry] {
        &self.entries
    }

    pub fn last_seq(&self) -> u64 {
        self.last_seq
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [TC-CORE-027] [TR14] [TR25]
    #[test]
    fn transcript_store_formats_cjk_compactly_and_spaces_ascii_words() {
        let mut store = TranscriptStore::new();

        assert!(store
            .upsert_translation_fragment(1, 1, Some(10), true, "", None, false)
            .is_none());

        store
            .upsert_translation_fragment(1, 1, Some(100), true, "你好", Some("zh-CN"), false)
            .expect("append cjk");
        store
            .upsert_translation_fragment(1, 1, Some(200), true, "世界", None, false)
            .expect("update cjk");
        store
            .upsert_translation_fragment(1, 1, Some(250), false, "Hello", Some("en-US"), false)
            .expect("append ascii");
        store
            .upsert_translation_fragment(1, 1, Some(300), false, "world", None, false)
            .expect("update ascii");

        let snap = store.snapshot();
        assert_eq!(snap.entries.len(), 1);
        assert_eq!(
            snap.entries[0].kind,
            TranscriptEntryKind::Translation {
                source_text: "你好世界".into(),
                target_text: "Hello world".into(),
                source_language_code: Some("zh-CN".into()),
                target_language_code: Some("en-US".into()),
                source_finished: false,
                target_finished: false,
            }
        );

        assert!(store.finalize_turn(1).is_some());
        assert!(store.finalize_turn(1).is_none());
    }

    /// [TC-P0B-001] [P0-B] [F4-AC1]
    #[test]
    fn merge_transcription_fragment_prevents_duplicate_final_summaries_and_handles_empty_finish() {
        let mut buf = String::new();
        let mut fin = false;

        // Incremental deltas followed by identical cumulative final summary (F4-E14)
        assert!(merge_transcription_fragment(
            &mut buf, &mut fin, "Hello ", false
        ));
        assert!(merge_transcription_fragment(
            &mut buf, &mut fin, "world.", false
        ));
        assert!(merge_transcription_fragment(
            &mut buf,
            &mut fin,
            "Hello world.",
            true
        ));
        assert_eq!(buf, "Hello world.");
        assert!(fin);
        // Repeated final packet is a no-op
        assert!(!merge_transcription_fragment(
            &mut buf,
            &mut fin,
            "Hello world.",
            true
        ));
        assert_eq!(buf, "Hello world.");

        // Cumulative summary that appends trailing punctuation replaces cleanly without doubling
        let mut zh = String::new();
        let mut zh_fin = false;
        assert!(merge_transcription_fragment(
            &mut zh,
            &mut zh_fin,
            "你好",
            false
        ));
        assert!(merge_transcription_fragment(
            &mut zh,
            &mut zh_fin,
            "世界",
            false
        ));
        assert!(merge_transcription_fragment(
            &mut zh,
            &mut zh_fin,
            "你好世界。",
            true
        ));
        assert_eq!(zh, "你好世界。");
        assert!(zh_fin);

        // Final packet carrying a genuine new trailing delta appends normally
        let mut tail = String::new();
        let mut tail_fin = false;
        assert!(merge_transcription_fragment(
            &mut tail,
            &mut tail_fin,
            "Good ",
            false
        ));
        assert!(merge_transcription_fragment(
            &mut tail,
            &mut tail_fin,
            "morning.",
            true
        ));
        assert_eq!(tail, "Good morning.");
        assert!(tail_fin);

        // Empty-text finish marker finalizes without altering accumulated text
        let mut empty_fin_buf = String::from("Done");
        let mut empty_fin = false;
        assert!(merge_transcription_fragment(
            &mut empty_fin_buf,
            &mut empty_fin,
            "",
            true
        ));
        assert_eq!(empty_fin_buf, "Done");
        assert!(empty_fin);
    }

    /// [TC-CORE-032] [TR26]
    #[test]
    fn transcript_entry_and_kind_debug_redact_user_text() {
        let kind = TranscriptEntryKind::Translation {
            source_text: "SECRET_SOURCE_PHRASE".into(),
            target_text: "SECRET_TARGET_PHRASE".into(),
            source_language_code: Some("zh".into()),
            target_language_code: Some("en".into()),
            source_finished: true,
            target_finished: true,
        };
        let entry = TranscriptEntry {
            entry_id: 7,
            conn_gen: 1,
            turn_gen: 2,
            clear_gen: 0,
            kind: kind.clone(),
            finalized: true,
        };
        let dk = format!("{kind:?}");
        let de = format!("{entry:?}");
        assert!(!dk.contains("SECRET_SOURCE_PHRASE") && !dk.contains("SECRET_TARGET_PHRASE"));
        assert!(!de.contains("SECRET_SOURCE_PHRASE") && !de.contains("SECRET_TARGET_PHRASE"));
        assert!(de.contains("<redacted len="));
    }
}
