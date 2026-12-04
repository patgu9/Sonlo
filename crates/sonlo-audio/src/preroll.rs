//! Rolling 300 ms pre-roll buffer, impulse-rejecting speech onset detector, and sample-watermark
//! release serializer (P0-5 / TR7 / TR23).

use std::collections::VecDeque;

#[derive(Debug, Clone)]
pub struct PreRollConfig {
    pub sample_rate: u32,
    pub preroll_ms: u32,
    pub chunk_ms: u32,
    pub frame_ms: u32,
    /// Minimum RMS level to consider a 10 ms frame voiced/active.
    pub speech_rms_threshold: f32,
    /// Minimum consecutive active frames required to confirm real speech and reject
    /// 2–4 ms mechanical keyclicks while preserving 55 ms soft short words ("Yes"/"好").
    pub min_active_frames: usize,
    /// Adaptive multiplier above tracked ambient noise floor RMS.
    pub noise_floor_multiplier: f32,
}

impl PreRollConfig {
    pub fn default_16k() -> Self {
        Self {
            sample_rate: 16_000,
            preroll_ms: 300,
            chunk_ms: 40, // 40 ms (640 samples @ 16 kHz), aligned with 20 ms tick & resampler block
            frame_ms: 10,
            speech_rms_threshold: 0.015,
            min_active_frames: 3, // 30 ms consecutive activity -> rejects 2-4 ms keyclicks, preserves 55 ms "Yes"!
            noise_floor_multiplier: 3.5,
        }
    }

    pub fn preroll_capacity_samples(&self) -> usize {
        ((u64::from(self.sample_rate) * u64::from(self.preroll_ms)) / 1000) as usize
    }

    pub fn chunk_samples(&self) -> usize {
        (((u64::from(self.sample_rate) * u64::from(self.chunk_ms)) / 1000) as usize).max(1)
    }

    pub fn frame_samples(&self) -> usize {
        (((u64::from(self.sample_rate) * u64::from(self.frame_ms)) / 1000) as usize).max(1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeechDecision {
    SilentDiscard,
    ConfirmedSpeech,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishPressResult {
    pub press_id: u64,
    pub decision: SpeechDecision,
    pub trailing_chunks: Vec<Vec<i16>>,
    pub total_uplink_samples: usize,
    pub release_cap_seq: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PressState {
    Idle,
    Buffering { press_id: u64 },
    Streaming { press_id: u64 },
}

/// Rolling pre-roll buffer & speech onset engine (single-threaded ownership in audio worker).
pub struct RollingPreRollEngine {
    cfg: PreRollConfig,
    state: PressState,
    cap_seq: u64,
    preroll_ring: VecDeque<f32>,
    detector_accum: Vec<f32>,
    noise_floor_rms: f32,
    consecutive_active_frames: usize,
    pending_pcm_out: Vec<i16>,
    total_uplink_samples: usize,
}

impl RollingPreRollEngine {
    pub fn new(cfg: PreRollConfig) -> Self {
        let cap = cfg.preroll_capacity_samples();
        Self {
            cfg,
            state: PressState::Idle,
            cap_seq: 0,
            preroll_ring: VecDeque::with_capacity(cap + 512),
            detector_accum: Vec::new(),
            noise_floor_rms: 0.001,
            consecutive_active_frames: 0,
            pending_pcm_out: Vec::new(),
            total_uplink_samples: 0,
        }
    }

    pub fn current_cap_seq(&self) -> u64 {
        self.cap_seq
    }

    pub fn is_speech_confirmed(&self) -> bool {
        matches!(self.state, PressState::Streaming { .. })
    }

    /// Starts a fresh PTT press. Strictly isolates audio so pre-press ambient frames never enter
    /// the rolling pre-roll buffer (TR7 / TR23).
    pub fn begin_press(&mut self, press_id: u64) {
        self.state = PressState::Buffering { press_id };
        self.preroll_ring.clear();
        self.detector_accum.clear();
        self.noise_floor_rms = 0.0015;
        self.consecutive_active_frames = 0;
        self.pending_pcm_out.clear();
        self.total_uplink_samples = 0;
    }

    /// Aborts the current press immediately (e.g., lock screen, stop, or barge-in cancel).
    pub fn reset_idle(&mut self) {
        self.state = PressState::Idle;
        self.preroll_ring.clear();
        self.detector_accum.clear();
        self.pending_pcm_out.clear();
        self.consecutive_active_frames = 0;
    }

    /// Pushes mono 16 kHz `f32` samples captured during the current press.
    /// Returns zero or more configured-duration (default 40 ms) PCM `i16` chunks ready for uplink.
    pub fn push_samples(&mut self, samples: &[f32]) -> Vec<Vec<i16>> {
        if matches!(self.state, PressState::Idle) || samples.is_empty() {
            return Vec::new();
        }
        self.cap_seq += samples.len() as u64;
        let mut out_chunks = Vec::new();
        let max_cap = self.cfg.preroll_capacity_samples();
        let frame_len = self.cfg.frame_samples();

        for &s in samples {
            match self.state {
                PressState::Idle => break,
                PressState::Buffering { press_id } => {
                    if max_cap > 0 {
                        while self.preroll_ring.len() >= max_cap {
                            self.preroll_ring.pop_front();
                        }
                        self.preroll_ring.push_back(s);
                    }
                    self.detector_accum.push(s);

                    if self.detector_accum.len() >= frame_len {
                        let confirmed = self.evaluate_detector_frame();
                        self.detector_accum.clear();
                        if confirmed {
                            self.state = PressState::Streaming { press_id };
                            for sample in self.preroll_ring.drain(..) {
                                self.pending_pcm_out.push(f32_to_i16(sample));
                            }
                            self.drain_full_chunks(&mut out_chunks);
                        }
                    }
                }
                PressState::Streaming { .. } => {
                    self.pending_pcm_out.push(f32_to_i16(s));
                    if self.pending_pcm_out.len() >= self.cfg.chunk_samples() {
                        self.drain_full_chunks(&mut out_chunks);
                    }
                }
            }
        }
        out_chunks
    }

    /// Serializes release at `release_cap_seq`, running a final detector check on any partial frame
    /// and flushing trailing partial (`< chunk_ms`) PCM samples if speech was confirmed (TR7 / TR23).
    pub fn finish_press(&mut self, release_cap_seq: u64) -> FinishPressResult {
        let press_id = match self.state {
            PressState::Idle => 0,
            PressState::Buffering { press_id } | PressState::Streaming { press_id } => press_id,
        };

        // Final detector pass on any trailing partial frame before declaring silent discard
        if matches!(self.state, PressState::Buffering { .. }) && !self.detector_accum.is_empty() {
            if self.evaluate_detector_frame() {
                self.state = PressState::Streaming { press_id };
                for sample in self.preroll_ring.drain(..) {
                    self.pending_pcm_out.push(f32_to_i16(sample));
                }
            }
            self.detector_accum.clear();
        }

        let (decision, trailing_chunks) = match self.state {
            PressState::Streaming { .. } => {
                let mut chunks = Vec::new();
                self.drain_full_chunks(&mut chunks);
                if !self.pending_pcm_out.is_empty() {
                    let tail = std::mem::take(&mut self.pending_pcm_out);
                    self.total_uplink_samples += tail.len();
                    chunks.push(tail);
                }
                (SpeechDecision::ConfirmedSpeech, chunks)
            }
            PressState::Buffering { .. } | PressState::Idle => {
                self.preroll_ring.clear();
                self.pending_pcm_out.clear();
                (SpeechDecision::SilentDiscard, Vec::new())
            }
        };

        let total = self.total_uplink_samples;
        self.state = PressState::Idle;
        self.consecutive_active_frames = 0;

        FinishPressResult {
            press_id,
            decision,
            trailing_chunks,
            total_uplink_samples: total,
            release_cap_seq,
        }
    }

    fn evaluate_detector_frame(&mut self) -> bool {
        let n = self.detector_accum.len();
        if n == 0 {
            return false;
        }
        let sum_sq: f32 = self.detector_accum.iter().map(|&x| x * x).sum();
        let rms = (sum_sq / n as f32).sqrt();
        let peak = self
            .detector_accum
            .iter()
            .fold(0.0_f32, |acc, &x| acc.max(x.abs()));

        // Reject sharp sub-frame impulses (mechanical keyclicks have very high crest factor
        // concentrated in <= 2 ms, whereas voiced/fricative speech sustains across multiple frames).
        let crest = if rms > 1e-6 { peak / rms } else { 0.0 };
        let dynamic_thresh = self
            .cfg
            .speech_rms_threshold
            .max(self.noise_floor_rms * self.cfg.noise_floor_multiplier);

        // An isolated huge-crest click (> 4.5x crest with short duration) does not count as speech
        // unless sustained across `min_active_frames` consecutive 10 ms frames.
        let is_active = rms >= dynamic_thresh && crest < 8.0;

        if is_active {
            self.consecutive_active_frames += 1;
            self.consecutive_active_frames >= self.cfg.min_active_frames
        } else {
            self.consecutive_active_frames = 0;
            // Slowly adapt ambient noise floor on quiet frames
            if rms < self.cfg.speech_rms_threshold {
                self.noise_floor_rms = self.noise_floor_rms * 0.92 + rms * 0.08;
            }
            false
        }
    }

    fn drain_full_chunks(&mut self, out: &mut Vec<Vec<i16>>) {
        let chunk_len = self.cfg.chunk_samples().max(1);
        while self.pending_pcm_out.len() >= chunk_len {
            let chunk: Vec<i16> = self.pending_pcm_out.drain(..chunk_len).collect();
            self.total_uplink_samples += chunk.len();
            out.push(chunk);
        }
    }
}

#[inline]
pub fn f32_to_i16(s: f32) -> i16 {
    let clamped = s.clamp(-1.0, 1.0);
    (clamped * 32767.0).round() as i16
}
