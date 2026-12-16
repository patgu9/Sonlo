use super::{
    write_pcm16_wav, Actor, Capture, CoreAction, CoreEvent, Duration, Instant,
    OrderedTurnAudioQueue, Output, OutputGateMode, Path, SessionConfig, SessionEvent,
    SessionTranslator, TransportState, TurnFault, TurnSession, TurnTimingTracker, VoiceStageEvent,
    VoiceTurn, INTER_TURN_PAUSE_MS, PTT_TICK_SAMPLES_16K,
};
use sonlo_audio::{
    playback::{PlaybackTag, PushOutcome},
    QueuePushResult,
};

pub(super) fn comfort_flush_chunk_20ms(chunk_idx: u32) -> [i16; PTT_TICK_SAMPLES_16K] {
    let mut buf = [0i16; PTT_TICK_SAMPLES_16K];
    let mut state = chunk_idx.wrapping_mul(0x9E37_79B9) ^ 0xA5A5_1234;
    for s in &mut buf {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let r = ((state >> 29) & 0b11) as i16;
        *s = r - 1;
    }
    buf
}

fn dump_turn_audio_if_enabled(dir: Option<&Path>, turn: &TurnSession<impl SessionTranslator>) {
    let Some(dir) = dir else {
        return;
    };
    if !turn.dump_in_16k.is_empty() {
        let p = dir.join(format!("turn_{}_in_16k.wav", turn.turn_gen));
        if let Err(e) = write_pcm16_wav(&p, 16_000, &turn.dump_in_16k) {
            tracing::warn!(error = %e, path = %p.display(), "failed to dump turn input WAV");
        }
    }
    if !turn.dump_out_24k.is_empty() {
        let p = dir.join(format!("turn_{}_out_24k.wav", turn.turn_gen));
        if let Err(e) = write_pcm16_wav(&p, 24_000, &turn.dump_out_24k) {
            tracing::warn!(error = %e, path = %p.display(), "failed to dump turn output WAV");
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum PlaybackEnd {
    Complete {
        has_follower: bool,
        tag: Option<PlaybackTag>,
    },
    Cancel,
}

#[derive(Default)]
pub(super) struct PlaybackQueue {
    audio: OrderedTurnAudioQueue,
    // A completed follower can leave draining_turns before its audio is released.
    buffered_tags: std::collections::HashMap<u64, PlaybackTag>,
    rejected_head: Option<u64>,
}

impl PlaybackQueue {
    pub(super) fn clear_all(&mut self) {
        self.audio.clear_all();
        self.buffered_tags.clear();
        self.rejected_head = None;
    }

    pub(super) fn enqueue_turn(&mut self, id: u64) {
        self.audio.enqueue_turn(id);
    }

    pub(super) fn push_audio(&mut self, id: u64, pcm: Vec<i16>) -> Vec<Vec<i16>> {
        self.audio.push_audio(id, pcm)
    }

    pub(super) fn head_turn_gen(&self) -> Option<u64> {
        self.audio.head_turn_gen()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.audio.is_empty()
    }

    #[cfg(test)]
    pub(super) fn buffered_chunks_for(&self, id: u64) -> usize {
        self.audio.buffered_chunks_for(id)
    }

    fn cancel_turn(&mut self, id: u64) -> Vec<(u64, Vec<Vec<i16>>)> {
        self.buffered_tags.remove(&id);
        self.audio.cancel_turn(id)
    }
}

pub(super) fn flush_turn_to_output<F>(
    done_tg: u64,
    end: PlaybackEnd,
    timings: &mut TurnTimingTracker,
    window: Duration,
    playback_queue: &mut PlaybackQueue,
    output_pipeline: &impl Output,
    on_event: &mut F,
) where
    F: FnMut(SessionEvent),
{
    let tag = match end {
        PlaybackEnd::Complete { tag, .. } => tag,
        PlaybackEnd::Cancel => None,
    };
    let was_head = playback_queue.head_turn_gen() == Some(done_tg);
    let (unblocked, has_follower, cancelled) = match end {
        PlaybackEnd::Complete { has_follower, .. } => (
            playback_queue.audio.mark_turn_complete(done_tg),
            has_follower,
            None,
        ),
        PlaybackEnd::Cancel => (playback_queue.cancel_turn(done_tg), false, Some(done_tg)),
    };
    let first = |tg| timings.0.get(&tg).map(|t| &t.written);
    if was_head && cancelled.is_none() {
        let followed_by_audio = !unblocked.is_empty() || has_follower;
        let pause = if followed_by_audio {
            INTER_TURN_PAUSE_MS
        } else {
            0
        };
        if let Some(tag) = tag {
            if output_pipeline.finish_tagged_turn_observed(tag, pause, first(done_tg))
                != PushOutcome::Accepted
            {
                output_pipeline.cancel_tagged_turn(tag);
                on_event(SessionEvent::VoiceTurnFaulted {
                    turn_gen: done_tg,
                    reason: TurnFault::PlaybackFull,
                });
            }
        } else {
            output_pipeline.finish_turn_observed(pause, first(done_tg));
        }
    }

    let current_head = playback_queue.head_turn_gen();
    let total_unblocked = unblocked.len();
    for (idx, (next_tg, chunks)) in unblocked.into_iter().enumerate() {
        if !chunks.is_empty() {
            on_event(SessionEvent::QueuedTurnUnblocked {
                done_turn_gen: done_tg,
                next_turn_gen: next_tg,
                buffered_chunks: chunks.len(),
            });
        }
        let next_already_completed = current_head != Some(next_tg);
        let more_follow = idx + 1 < total_unblocked || current_head.is_some() || has_follower;
        let pause = if more_follow { INTER_TURN_PAUSE_MS } else { 0 };
        if let Some(tag) = playback_queue.buffered_tags.remove(&next_tg) {
            let accepted = chunks.iter().all(|ch| {
                output_pipeline.push_turn_pcm24k_observed(tag, ch, first(next_tg))
                    == PushOutcome::Accepted
            });
            if !accepted
                || (next_already_completed
                    && output_pipeline.finish_tagged_turn_observed(tag, pause, first(next_tg))
                        != PushOutcome::Accepted)
            {
                output_pipeline.cancel_tagged_turn(tag);
                if !next_already_completed {
                    playback_queue.rejected_head = Some(next_tg);
                }
                on_event(SessionEvent::VoiceTurnFaulted {
                    turn_gen: next_tg,
                    reason: TurnFault::PlaybackFull,
                });
            }
        } else {
            for ch in chunks {
                output_pipeline.push_pcm24k_observed(&ch, first(next_tg));
            }
            if next_already_completed {
                output_pipeline.finish_turn_observed(pause, first(next_tg));
            }
        }
    }

    timings.resolve(current_head, cancelled, window, on_event);
    if cancelled.is_none() && !has_follower && playback_queue.is_empty() {
        output_pipeline.mark_turn_draining();
    }
}

impl<T: SessionTranslator, F: FnMut(SessionEvent), I: Capture> Actor<T, F, I> {
    pub(super) fn cancel_voice(&mut self, id: u64, output: &impl Output) {
        self.cancel_voice_queue(id, output, false);
    }

    fn clear_rejected_head(&mut self, output: &impl Output) {
        if let Some(id) = self.playback_queue.rejected_head.take() {
            self.cancel_voice_queue(id, output, true);
        }
    }

    fn cancel_voice_queue(
        &mut self,
        mut id: u64,
        output: &impl Output,
        mut already_cancelled: bool,
    ) {
        loop {
            if let Some(stage) = &self.stage {
                stage.cancel_turn(id);
            }
            if let Some(turn) = self
                .draining_turns
                .iter_mut()
                .chain(&mut self.active_turn)
                .find(|t| t.turn_gen == id)
            {
                if let Some(tag) = turn.tag.take().filter(|_| !already_cancelled) {
                    output.cancel_tagged_turn(tag);
                }
                turn.voice_pending = None;
                turn.dump_out_24k.clear();
            }
            flush_turn_to_output(
                id,
                PlaybackEnd::Cancel,
                &mut self.timings,
                self.window,
                &mut self.playback_queue,
                output,
                &mut self.on_event,
            );
            let Some(next) = self.playback_queue.rejected_head.take() else {
                break;
            };
            id = next;
            already_cancelled = true;
        }
    }

    pub(super) fn handle_voice_event(
        &mut self,
        event: VoiceStageEvent,
        output: &impl Output,
        config: &SessionConfig,
    ) {
        let (turn_gen, reason) = match event {
            VoiceStageEvent::WorkerFailed(reason) => {
                let ids: Vec<_> = self
                    .draining_turns
                    .iter()
                    .chain(&self.active_turn)
                    .filter(|t| t.voice_pending.is_some() || t.tag.is_some())
                    .map(|t| t.turn_gen)
                    .collect();
                for id in ids {
                    self.cancel_voice(id, output);
                }
                (self.on_event)(SessionEvent::VoiceWorkerFailed { reason });
                return;
            }
            VoiceStageEvent::TurnFaulted(id, reason) => (id, reason),
            VoiceStageEvent::Drained(id) => {
                if let Some(t) = self
                    .draining_turns
                    .iter_mut()
                    .chain(&mut self.active_turn)
                    .find(|t| t.turn_gen == id)
                {
                    t.voice_pending = None;
                }
                return;
            }
            VoiceStageEvent::Audio(id, pcm) => {
                let Some(t) = self
                    .draining_turns
                    .iter_mut()
                    .chain(&mut self.active_turn)
                    .find(|t| t.turn_gen == id && t.voice_pending.is_some())
                else {
                    return;
                };
                if self.sm.safety_gate().output_mode() != OutputGateMode::Translated {
                    self.cancel_voice(id, output);
                    return;
                }
                if let Some(tag) = t.tag {
                    let dump_len = t.dump_out_24k.len();
                    if config.dump_audio_dir.is_some() {
                        t.dump_out_24k.extend_from_slice(&pcm);
                    }
                    match self.playback_queue.audio.try_push_audio(id, pcm) {
                        QueuePushResult::Ready(chunks) => {
                            if chunks.iter().all(|chunk| {
                                output.push_turn_pcm24k_observed(
                                    tag,
                                    chunk,
                                    t.timing.as_ref().map(|t| &t.written),
                                ) == PushOutcome::Accepted
                            }) {
                                return;
                            }
                        }
                        QueuePushResult::Buffered => {
                            self.playback_queue.buffered_tags.insert(id, tag);
                            return;
                        }
                        QueuePushResult::Ignored => {
                            t.dump_out_24k.truncate(dump_len);
                            return;
                        }
                        QueuePushResult::Full(_) => {}
                    }
                }
                (id, TurnFault::PlaybackFull)
            }
        };
        self.cancel_voice(turn_gen, output);
        (self.on_event)(SessionEvent::VoiceTurnFaulted { turn_gen, reason });
    }

    pub(super) fn render_turns(
        &mut self,
        output_pipeline: &impl Output,
        config: &SessionConfig,
        accumulate_conn_usage: &mut impl FnMut(&T),
    ) {
        self.clear_rejected_head(output_pipeline);
        let mut completed = Vec::new();
        let translated = self.sm.safety_gate().output_mode() == OutputGateMode::Translated;
        if self.stage.is_some() && !translated {
            let pending = self.sm.pending_turn().map(|turn| turn.turn_gen);
            let mut keep = None;
            for turn in self.draining_turns.iter_mut().chain(&mut self.active_turn) {
                if pending == Some(turn.turn_gen) && turn.conn_gen.is_none() {
                    keep = pending;
                } else {
                    turn.voice = None;
                    if turn.voice_pending.is_some() {
                        if let Some(stage) = &self.stage {
                            stage.cancel_turn(turn.turn_gen);
                        }
                        turn.voice_pending = None;
                        if let Some(tag) = turn.tag.take() {
                            output_pipeline.cancel_tagged_turn(tag);
                        }
                    }
                }
            }
            if self.playback_queue.head_turn_gen() != keep {
                while let Some(head) = self.playback_queue.head_turn_gen() {
                    if Some(head) == keep {
                        break;
                    }
                    for (released, _) in self.playback_queue.cancel_turn(head) {
                        self.playback_queue.buffered_tags.remove(&released);
                    }
                }
                output_pipeline.flush_barge_in();
            }
        }
        for (idx, turn) in self
            .draining_turns
            .iter_mut()
            .chain(&mut self.active_turn)
            .enumerate()
        {
            if let Some(voice) = turn.voice.as_mut().filter(|_| translated) {
                loop {
                    match voice.poll(Instant::now()) {
                        Ok(Some((pcm, last))) => {
                            if config.dump_audio_dir.is_some() {
                                turn.dump_out_24k.extend_from_slice(&pcm);
                            }
                            for chunk in self.playback_queue.push_audio(turn.turn_gen, pcm) {
                                output_pipeline.push_pcm24k_observed(
                                    &chunk,
                                    turn.timing.as_ref().map(|t| &t.written),
                                );
                            }
                            if last {
                                break;
                            }
                        }
                        Ok(None) => break,
                        Err(_) => {
                            turn.voice = None;
                            turn.dump_out_24k.clear();
                            flush_turn_to_output(
                                turn.turn_gen,
                                PlaybackEnd::Cancel,
                                &mut self.timings,
                                self.window,
                                &mut self.playback_queue,
                                output_pipeline,
                                &mut self.on_event,
                            );
                            break;
                        }
                    }
                }
            }
            if let Some(reason) = turn.completion {
                if turn.voice_pending.is_none()
                    && turn.voice.as_ref().is_none_or(VoiceTurn::is_drained)
                {
                    completed.push((idx, reason));
                }
            }
        }
        for (idx, reason) in completed.into_iter().rev() {
            let Some(done_turn) = self.draining_turns.remove(idx) else {
                continue;
            };
            let done_tg = done_turn.turn_gen;
            dump_turn_audio_if_enabled(config.dump_audio_dir.as_deref(), &done_turn);
            if let Some(c) = done_turn.client {
                accumulate_conn_usage(&c);
                c.close_connection(c.conn_gen());
            }
            if !done_turn.input_buf.is_empty() {
                self.all_input_transcripts.push(done_turn.input_buf);
            }
            if !done_turn.output_buf.is_empty() {
                self.all_output_transcripts.push(done_turn.output_buf);
            }
            self.turns_completed += 1;

            let has_follower = self.active_turn.is_some() || !self.draining_turns.is_empty();
            flush_turn_to_output(
                done_tg,
                PlaybackEnd::Complete {
                    has_follower,
                    tag: done_turn.tag,
                },
                &mut self.timings,
                self.window,
                &mut self.playback_queue,
                output_pipeline,
                &mut self.on_event,
            );

            self.clear_rejected_head(output_pipeline);
            if has_follower {
                let _ = self.sm.handle_event(
                    CoreEvent::TailRenderConfirmed { turn_gen: done_tg },
                    self.session_start.elapsed(),
                );
                (self.on_event)(SessionEvent::BackgroundTurnCompleted {
                    turn_gen: done_tg,
                    reason: reason.into(),
                });
            } else {
                self.final_hw_drain = Some((done_tg, Instant::now(), None));
            }
        }
    }
    pub(super) async fn send_input(
        &mut self,
        chunk_f32: Vec<f32>,
        config: &SessionConfig,
        output_pipeline: &impl Output,
    ) -> bool {
        let timing = self
            .active_turn
            .as_ref()
            .and_then(|turn| turn.timing.as_ref());
        if !chunk_f32.is_empty() {
            if self.sm.state() == TransportState::PassthroughLive {
                if self.stage.is_none()
                    && config.offline_voice_policy
                        == sonlo_core::OfflineVoicePolicy::AllowOnFreshPress
                    && self.sm.safety_gate().is_capture_open()
                    && self.sm.safety_gate().output_mode() == OutputGateMode::Passthrough
                {
                    let audible = output_pipeline.push_raw(&chunk_f32, 16_000);
                    if !self.speech_confirmed_notified && audible {
                        let actions = self.sm.handle_event(
                            CoreEvent::PassthroughFirstNonZeroSample {
                                turn_gen: self.sm.active_turn_gen(),
                            },
                            self.session_start.elapsed(),
                        );
                        if actions
                            .iter()
                            .any(|a| matches!(a, CoreAction::TranscriptDelta(_)))
                        {
                            self.speech_confirmed_notified = true;
                            (self.on_event)(SessionEvent::Notice {
                                message: "原声直通（未翻译）".into(),
                            });
                        }
                    }
                }
            } else {
                if let Some(t) = timing {
                    if self.mic_capture.is_none() {
                        t.capture.get_or_init(Instant::now);
                    }
                }
                let chunks_to_send = self.preroll.push_samples(&chunk_f32);
                if self.preroll.is_speech_confirmed() {
                    if let Some(t) = timing {
                        t.confirmed.get_or_init(Instant::now);
                    }
                }
                if !chunks_to_send.is_empty() && !self.speech_confirmed_notified {
                    self.speech_confirmed_notified = true;
                    let _ = self.sm.handle_event(
                        CoreEvent::SpeechConfirmed {
                            press_id: self.press_seq,
                        },
                        self.session_start.elapsed(),
                    );
                }
                if let Some(ref mut turn) = self.active_turn {
                    let record_dump = self.stage.is_none() && config.dump_audio_dir.is_some();
                    let mut send_ok = true;
                    for pcm16 in chunks_to_send {
                        if !turn.send_or_buffer_pcm16(pcm16, record_dump).await {
                            send_ok = false;
                            break;
                        }
                    }
                    if !send_ok {
                        self.fault = Some(("outbound backpressure timeout".into(), true));
                        return false;
                    }
                }
            }
        }
        true
    }
}
