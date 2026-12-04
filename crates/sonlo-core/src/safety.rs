//! Lock-free atomic safety gate closing TR4 & TR19.
//!
//! Packs `(safety_gen: u32, capture_gen: u29, capture_open: u1, output_mode: u2)` into a single
//! `AtomicU64` word so synchronous safety closes (`stop_session`, `force_release_ptt`, `on_ptt_up`)
//! and core `try_open_gate` CAS operations have zero TOCTOU race window and zero mutex locks
//! inside real-time audio callbacks.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::types::OutputGateMode;

const OUTPUT_MASK: u64 = 0b11;
const CAPTURE_OPEN_BIT: u64 = 1 << 2;
const CAPTURE_GEN_SHIFT: u32 = 3;
const CAPTURE_GEN_BITS: u32 = 29;
const CAPTURE_GEN_MASK: u64 = (1u64 << CAPTURE_GEN_BITS) - 1;
const SAFETY_GEN_SHIFT: u32 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateOpenRejected {
    StaleSafetyGen,
    StaleCaptureGen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PackedGate {
    safety_gen: u32,
    capture_gen: u32,
    capture_open: bool,
    output_mode: OutputGateMode,
}

impl PackedGate {
    fn encode(self) -> u64 {
        let out = (self.output_mode as u64) & OUTPUT_MASK;
        let cap = if self.capture_open {
            CAPTURE_OPEN_BIT
        } else {
            0
        };
        let cgen = (u64::from(self.capture_gen) & CAPTURE_GEN_MASK) << CAPTURE_GEN_SHIFT;
        let sgen = u64::from(self.safety_gen) << SAFETY_GEN_SHIFT;
        sgen | cgen | cap | out
    }

    fn decode(word: u64) -> Self {
        let output_mode = OutputGateMode::from_u8((word & OUTPUT_MASK) as u8);
        let capture_open = (word & CAPTURE_OPEN_BIT) != 0;
        let capture_gen = ((word >> CAPTURE_GEN_SHIFT) & CAPTURE_GEN_MASK) as u32;
        let safety_gen = (word >> SAFETY_GEN_SHIFT) as u32;
        Self {
            safety_gen,
            capture_gen,
            capture_open,
            output_mode,
        }
    }
}

/// Shared lock-free atomic audio gate accessed by Platform Shell, Core Actor, and Audio Callbacks.
#[derive(Debug, Default)]
pub struct SafetyGate {
    word: AtomicU64,
}

impl SafetyGate {
    pub fn new() -> Self {
        Self {
            word: AtomicU64::new(
                PackedGate {
                    safety_gen: 0,
                    capture_gen: 0,
                    capture_open: false,
                    output_mode: OutputGateMode::Silence,
                }
                .encode(),
            ),
        }
    }

    #[inline]
    pub fn safety_gen(&self) -> u64 {
        u64::from(PackedGate::decode(self.word.load(Ordering::SeqCst)).safety_gen)
    }

    #[inline]
    pub fn capture_gen(&self) -> u64 {
        u64::from(PackedGate::decode(self.word.load(Ordering::SeqCst)).capture_gen)
    }

    #[inline]
    pub fn snapshot_gens(&self) -> (u64, u64) {
        let p = PackedGate::decode(self.word.load(Ordering::SeqCst));
        (u64::from(p.safety_gen), u64::from(p.capture_gen))
    }

    #[inline]
    pub fn is_capture_open(&self) -> bool {
        PackedGate::decode(self.word.load(Ordering::SeqCst)).capture_open
    }

    #[inline]
    pub fn output_mode(&self) -> OutputGateMode {
        PackedGate::decode(self.word.load(Ordering::SeqCst)).output_mode
    }

    fn update_word<R>(&self, mut f: impl FnMut(&mut PackedGate) -> R) -> R {
        let mut cur = self.word.load(Ordering::SeqCst);
        loop {
            let mut p = PackedGate::decode(cur);
            let out = f(&mut p);
            let next = p.encode();
            match self
                .word
                .compare_exchange(cur, next, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return out,
                Err(actual) => cur = actual,
            }
        }
    }

    /// Synchronously advances `safety_gen` and `capture_gen`, forcing `capture = false` and
    /// `output = Silence`. Called immediately on the caller thread for `stop_session` and
    /// `force_release_ptt` (lock screen, sleep, mic disconnect, permission revoked, etc.).
    pub fn sync_force_close_all(&self) -> u64 {
        self.update_word(|p| {
            p.safety_gen = p.safety_gen.wrapping_add(1);
            p.capture_gen = (p.capture_gen.wrapping_add(1)) & (CAPTURE_GEN_MASK as u32);
            p.capture_open = false;
            p.output_mode = OutputGateMode::Silence;
            u64::from(p.safety_gen)
        })
    }

    /// Synchronously handles normal `on_ptt_up` on the caller thread:
    /// - Always closes `capture_open = false` and advances `capture_gen`.
    /// - If `is_passthrough_live == true`, also advances `safety_gen` and closes `output = Silence`.
    /// - If `is_passthrough_live == false` (i.e. `Translating`), preserves `output_mode` so tail
    ///   translation audio continues uninterrupted until rendered.
    pub fn sync_on_ptt_up(&self, is_passthrough_live: bool) -> (u64, u64) {
        self.update_word(|p| {
            p.capture_open = false;
            p.capture_gen = (p.capture_gen.wrapping_add(1)) & (CAPTURE_GEN_MASK as u32);
            // Also inspect live atomic `output_mode` so a race with mid-turn disconnect
            // (`Translating -> PassthroughLive`) still closes passthrough output atomically.
            if is_passthrough_live || p.output_mode == OutputGateMode::Passthrough {
                p.safety_gen = p.safety_gen.wrapping_add(1);
                p.output_mode = OutputGateMode::Silence;
            }
            (u64::from(p.safety_gen), u64::from(p.capture_gen))
        })
    }

    /// Atomically sets `output_mode = Silence` without advancing `safety_gen` (for normal tail end
    /// or silent false-tap discard).
    pub fn close_output_silence(&self) {
        self.update_word(|p| {
            p.output_mode = OutputGateMode::Silence;
        });
    }

    /// Atomically attempts to open capture and/or output gates via CAS.
    /// Rejects stale `expected_safety_gen` or stale `expected_capture_gen`, completely closing the
    /// TR19 race window where a concurrent lock screen or release occurs after core reads state.
    pub fn try_open_gate(
        &self,
        expected_safety_gen: u64,
        expected_capture_gen: u64,
        open_capture: bool,
        output: OutputGateMode,
    ) -> Result<(), GateOpenRejected> {
        let mut cur = self.word.load(Ordering::SeqCst);
        loop {
            let p = PackedGate::decode(cur);
            if u64::from(p.safety_gen) != expected_safety_gen {
                return Err(GateOpenRejected::StaleSafetyGen);
            }
            if (open_capture || output == OutputGateMode::Passthrough)
                && (u64::from(p.capture_gen) != expected_capture_gen)
            {
                return Err(GateOpenRejected::StaleCaptureGen);
            }

            let next = PackedGate {
                safety_gen: p.safety_gen,
                capture_gen: p.capture_gen,
                capture_open: open_capture,
                output_mode: output,
            }
            .encode();

            match self
                .word
                .compare_exchange(cur, next, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return Ok(()),
                Err(actual) => cur = actual,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::thread;

    use super::*;

    /// [TC-CORE-025] [TR4] [TR19]
    #[test]
    fn safety_gate_blocks_stale_safety_gen_and_capture_gen_and_handles_ptt_up_modes() {
        let gate = SafetyGate::new();
        let (s_gen, c_gen) = gate.snapshot_gens();

        let new_s_gen = gate.sync_force_close_all();
        assert!(new_s_gen > s_gen);
        assert!(!gate.is_capture_open());
        assert_eq!(gate.output_mode(), OutputGateMode::Silence);

        assert_eq!(
            gate.try_open_gate(s_gen, c_gen, true, OutputGateMode::Passthrough),
            Err(GateOpenRejected::StaleSafetyGen)
        );
        assert!(!gate.is_capture_open());
        assert_eq!(gate.output_mode(), OutputGateMode::Silence);

        let (s2, c2) = gate.snapshot_gens();
        gate.try_open_gate(s2, c2, true, OutputGateMode::Translated)
            .expect("open translating gate");
        gate.sync_on_ptt_up(false);
        assert!(!gate.is_capture_open());
        assert_eq!(gate.output_mode(), OutputGateMode::Translated);
        assert_eq!(
            gate.try_open_gate(s2, c2, true, OutputGateMode::Passthrough),
            Err(GateOpenRejected::StaleCaptureGen)
        );

        let (s3, c3) = gate.snapshot_gens();
        gate.try_open_gate(s3, c3, true, OutputGateMode::Passthrough)
            .expect("open passthrough gate");
        let (s4, c4) = gate.sync_on_ptt_up(true);
        assert!(s4 > s3);
        assert!(c4 > c3);
        assert!(!gate.is_capture_open());
        assert_eq!(gate.output_mode(), OutputGateMode::Silence);
    }

    /// [TC-CORE-026] [TR19]
    #[test]
    fn safety_gate_concurrent_force_close_never_allows_stale_reopen() {
        let gate = Arc::new(SafetyGate::new());
        let (stale_s, stale_c) = gate.snapshot_gens();
        let barrier = Arc::new(std::sync::Barrier::new(2));

        let closer_gate = Arc::clone(&gate);
        let closer_barrier = Arc::clone(&barrier);
        let closer = thread::spawn(move || {
            closer_barrier.wait();
            for _ in 0..500 {
                closer_gate.sync_force_close_all();
            }
        });
        barrier.wait();
        let _race_attempt = gate.try_open_gate(stale_s, stale_c, true, OutputGateMode::Passthrough);
        closer.join().expect("closer thread panicked");

        assert_eq!(gate.safety_gen(), stale_s + 500);
        assert_eq!(
            gate.try_open_gate(stale_s, stale_c, true, OutputGateMode::Passthrough),
            Err(GateOpenRejected::StaleSafetyGen)
        );
        assert_eq!(gate.output_mode(), OutputGateMode::Silence);
        assert!(!gate.is_capture_open());

        // Racing sync_on_ptt_up(false) after Translating -> PassthroughLive must still silence output.
        let (s2, c2) = gate.snapshot_gens();
        gate.try_open_gate(s2, c2, true, OutputGateMode::Passthrough)
            .expect("open passthrough");
        let (s3, _c3) = gate.sync_on_ptt_up(false);
        assert_eq!(s3, s2 + 1);
        assert_eq!(gate.output_mode(), OutputGateMode::Silence);
        assert!(!gate.is_capture_open());
    }
}
