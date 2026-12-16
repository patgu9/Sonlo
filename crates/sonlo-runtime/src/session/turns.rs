use super::{
    comfort_flush_chunk_20ms, merge_transcription_fragment, Actor, Arc, Capture, Duration, Instant,
    Output, OutputGateMode, SessionConfig, SessionEvent, SessionTranslator, TaggedServerEvent,
    TranslatorEvent, TransportState, TurnSession, TurnTiming, VecDeque, VoiceStage, VoiceTurn,
    LIVE_TAIL_MAX_FLUSH_CHUNKS, LIVE_TAIL_SILENCE_CONVERGE_SAMPLES_24K,
    LIVE_TAIL_SPEECH_ACTIVE_HOLD_MS, MAX_PENDING_UPLINK_CHUNKS, OUTBOUND_SEND_TIMEOUT,
};

impl<T: SessionTranslator> TurnSession<T> {
    pub(super) fn new(
        turn_gen: u64,
        timing: Option<Arc<TurnTiming>>,
        stage: Option<&VoiceStage>,
    ) -> Self {
        Self {
            voice: stage
                .filter(|s| !s.streaming())
                .map(|_| VoiceTurn::default()),
            tag: None,
            voice_pending: stage.and_then(|s| s.reserve(turn_gen)),
            completion: None,
            timing,
            turn_gen,
            conn_gen: None,
            connected_at: None,
            client: None,
            pending_uplink: VecDeque::new(),
            turn_started: false,
            sent_any_audio: false,
            started_at: Instant::now(),
            first_audio_latency_ms: None,
            last_audible_audio_at: None,
            non_silent_downlink_frames: 0,
            consecutive_silent_samples_24k: 0,
            tail_silence_chunks_remaining: 0,
            tail_silence_chunks_sent: 0,
            tail_end_turn_sent: false,
            tail_end_turn_sent_at: None,
            tail_entered_at: None,
            input_buf: String::new(),
            output_buf: String::new(),
            input_finished: false,
            output_finished: false,
            dump_in_16k: Vec::new(),
            dump_out_24k: Vec::new(),
        }
    }

    pub(super) fn complete(&mut self, reason: &'static str, stage: Option<&VoiceStage>) {
        if self.completion.is_none() {
            self.completion = Some(reason);
            if let Some(s) = stage.filter(|_| self.voice_pending.is_some()) {
                s.finish(self.turn_gen);
            }
            if let (Some(voice), Some(stage)) = (&mut self.voice, stage) {
                let _ = voice.finish(stage);
            }
        }
    }

    pub(super) fn cancel(&mut self, accumulate_usage: &mut impl FnMut(&T)) {
        if let Some(client) = self.client.take() {
            let conn_gen = client.conn_gen();
            client.invalidate_turn(conn_gen, self.turn_gen);
            accumulate_usage(&client);
            client.close_connection(conn_gen);
        }
    }

    pub(super) async fn attach_client(
        &mut self,
        conn_gen: u64,
        connected_at: Instant,
        client: T,
    ) -> bool {
        if let Some(timing) = &self.timing {
            let _ = timing.conn_gen.set(conn_gen);
        }
        self.conn_gen = Some(conn_gen);
        self.connected_at = Some(connected_at);
        self.client = Some(client);
        while let Some(chunk) = self.pending_uplink.pop_front() {
            if !self.send_or_buffer_pcm16(chunk, false).await {
                return false;
            }
        }
        true
    }

    pub(super) async fn end_turn(&mut self) -> bool {
        if let Some(client) = &self.client {
            self.tail_end_turn_sent = true;
            self.tail_end_turn_sent_at = Some(Instant::now());
            self.consecutive_silent_samples_24k = 0;
            return matches!(
                tokio::time::timeout(OUTBOUND_SEND_TIMEOUT, client.end_turn(self.turn_gen)).await,
                Ok(Ok(()))
            );
        }
        true
    }

    pub(super) async fn send_or_buffer_pcm16(
        &mut self,
        pcm16: Vec<i16>,
        record_dump: bool,
    ) -> bool {
        if pcm16.is_empty() {
            return true;
        }
        if record_dump {
            self.dump_in_16k.extend_from_slice(&pcm16);
        }
        if let Some(ref client) = self.client {
            // A silent press must leave the socket reusable, with no open activity.
            if !self.turn_started {
                if !matches!(
                    tokio::time::timeout(OUTBOUND_SEND_TIMEOUT, client.start_turn(self.turn_gen))
                        .await,
                    Ok(Ok(()))
                ) {
                    return false;
                }
                self.turn_started = true;
            }
            match tokio::time::timeout(
                OUTBOUND_SEND_TIMEOUT,
                client.send_speech(
                    self.turn_gen,
                    &pcm16,
                    self.timing.as_ref().map(|t| &t.network),
                ),
            )
            .await
            {
                Ok(Ok(())) => {
                    self.sent_any_audio = true;
                    true
                }
                _ => false,
            }
        } else {
            while self.pending_uplink.len() >= MAX_PENDING_UPLINK_CHUNKS {
                self.pending_uplink.pop_front();
            }
            self.pending_uplink.push_back(pcm16);
            true
        }
    }
}
impl<T: SessionTranslator, F: FnMut(SessionEvent), I: Capture> Actor<T, F, I> {
    pub(super) async fn advance_tails(&mut self, config: &SessionConfig) -> bool {
        for (idx, turn) in self.draining_turns.iter_mut().enumerate() {
            if turn.completion.is_some() {
                continue;
            }
            if let Some(ref client) = turn.client {
                let model_still_speaking = self.needs_tail_silence_flush
                    && !turn.tail_end_turn_sent
                    && turn.tail_silence_chunks_sent < LIVE_TAIL_MAX_FLUSH_CHUNKS
                    && turn.last_audible_audio_at.is_some_and(|t| {
                        t.elapsed() < Duration::from_millis(LIVE_TAIL_SPEECH_ACTIVE_HOLD_MS)
                    });

                if turn.tail_silence_chunks_remaining > 0 || model_still_speaking {
                    let flush_chunk = comfort_flush_chunk_20ms(turn.tail_silence_chunks_sent);
                    if !matches!(
                        tokio::time::timeout(
                            OUTBOUND_SEND_TIMEOUT,
                            client.send_pcm16_chunk(turn.turn_gen, &flush_chunk),
                        )
                        .await,
                        Ok(Ok(()))
                    ) {
                        self.tail_fault = Some((idx, "tail audio failed".into(), true));
                        return false;
                    }
                    turn.tail_silence_chunks_remaining =
                        turn.tail_silence_chunks_remaining.saturating_sub(1);
                    turn.tail_silence_chunks_sent += 1;
                } else if !turn.tail_end_turn_sent && !turn.end_turn().await {
                    self.tail_fault = Some((idx, "tail end failed".into(), true));
                    return false;
                }
            }

            let silence_converged = !config.mock_local
                && turn.tail_end_turn_sent
                && turn
                    .tail_end_turn_sent_at
                    .is_some_and(|t_end| t_end.elapsed() >= Duration::from_millis(800))
                && turn.non_silent_downlink_frames > 0
                && turn.consecutive_silent_samples_24k >= LIVE_TAIL_SILENCE_CONVERGE_SAMPLES_24K;
            let idle_timed_out = !config.mock_local
                && turn.tail_end_turn_sent
                && turn.tail_end_turn_sent_at.is_some_and(|t_end| {
                    match turn.last_audible_audio_at {
                        Some(last) => last.max(t_end).elapsed() >= Duration::from_secs(3),
                        None => t_end.elapsed() >= Duration::from_secs(8),
                    }
                });
            let absolute_timed_out = turn.tail_entered_at.is_some_and(|t| {
                t.elapsed() >= Duration::from_secs(if config.mock_local { 3 } else { 15 })
            });

            let local_completion = config.mock_local
                && absolute_timed_out
                && turn.tail_end_turn_sent
                && turn.non_silent_downlink_frames > 0;
            if absolute_timed_out && !local_completion {
                self.tail_fault = Some((idx, "tail timeout".into(), false));
                return false;
            }
            if silence_converged || idle_timed_out || local_completion {
                turn.complete("已完整排空", self.stage.as_ref());
            }
        }
        true
    }
    pub(super) fn handle_server_event(
        &mut self,
        maybe_tagged: Option<TaggedServerEvent>,
        lang_ver: u64,
        output_pipeline: &impl Output,
        config: &SessionConfig,
        mut accumulate_conn_usage: impl FnMut(&T),
        #[cfg(test)] recording: &mut super::tests::Recording,
    ) -> bool {
        if let Some(TaggedServerEvent {
            conn_gen,
            lang_ver: event_lang,
            event,
        }) = maybe_tagged
        {
            enum TargetTurn {
                Active,
                Draining(usize),
            }
            if event_lang != lang_ver {
                return false;
            }
            if self
                .ready_client
                .as_ref()
                .is_some_and(|(rcg, _, _)| *rcg == conn_gen)
            {
                if let TranslatorEvent::Disconnected { reason, .. } = event {
                    if let Some((rcg, old_c, _)) = self.ready_client.take() {
                        accumulate_conn_usage(&old_c);
                        old_c.close_connection(rcg);
                    }
                    if self.sm.state() == TransportState::Ready
                        && self.active_turn.is_none()
                        && self.draining_turns.is_empty()
                        && self.final_hw_drain.is_none()
                    {
                        self.fault = Some((reason, false));
                    } else if matches!(
                        self.sm.state(),
                        TransportState::Translating | TransportState::Tail
                    ) {
                        self.next_socket_loss = Some(reason);
                    }
                }
                return false;
            }
            let target = if self
                .active_turn
                .as_ref()
                .is_some_and(|t| t.conn_gen == Some(conn_gen))
            {
                Some(TargetTurn::Active)
            } else {
                self.draining_turns
                    .iter()
                    .position(|t| t.conn_gen == Some(conn_gen))
                    .map(TargetTurn::Draining)
            };

            if let Some(target_loc) = target {
                let mut disconnected_active_reason: Option<String> = None;

                let maybe_turn = match target_loc {
                    TargetTurn::Active => self.active_turn.as_mut(),
                    TargetTurn::Draining(idx) => self.draining_turns.get_mut(idx),
                };
                if let Some(turn) = maybe_turn {
                    let tg = turn.turn_gen;

                    #[cfg(test)]
                    let _release_after_disconnect =
                        if matches!(event, TranslatorEvent::Disconnected { .. }) {
                            recording.release.take()
                        } else {
                            None
                        };

                    if turn.completion.is_some() {
                        return false;
                    }
                    match event {
                        TranslatorEvent::ModelAudioPcm24k { pcm_samples, .. } => {
                            if self.stage.is_none() && config.dump_audio_dir.is_some() {
                                turn.dump_out_24k.extend_from_slice(&pcm_samples);
                            }
                            let peak = pcm_samples
                                .iter()
                                .map(|s| s.unsigned_abs())
                                .max()
                                .unwrap_or(0);
                            let is_audible = peak > 32;
                            if is_audible {
                                if turn.first_audio_latency_ms.is_none() {
                                    let latency_ms = turn.started_at.elapsed().as_millis() as u64;
                                    turn.first_audio_latency_ms = Some(latency_ms);
                                    (self.on_event)(SessionEvent::FirstAudioLatency {
                                        turn_gen: tg,
                                        latency_ms,
                                        active_head_turn_gen: self.playback_queue.head_turn_gen(),
                                        route: output_pipeline.route().to_string(),
                                    });
                                }
                                turn.last_audible_audio_at = Some(Instant::now());
                                turn.non_silent_downlink_frames += 1;
                                turn.consecutive_silent_samples_24k = 0;
                            } else if turn.tail_end_turn_sent && turn.non_silent_downlink_frames > 0
                            {
                                turn.consecutive_silent_samples_24k += pcm_samples.len();
                            }

                            if self.sm.safety_gate().output_mode() == OutputGateMode::Translated {
                                if let Some(voice_stage) = &self.stage {
                                    if turn.voice_pending.is_some() {
                                        if voice_stage.submit(tg, pcm_samples).is_err() {
                                            turn.voice_pending = None;
                                        }
                                    } else if let Some(voice) = &mut turn.voice {
                                        let _ = voice.submit(voice_stage, pcm_samples);
                                    }
                                } else {
                                    for chunk in self.playback_queue.push_audio(tg, pcm_samples) {
                                        output_pipeline.push_pcm24k_observed(
                                            &chunk,
                                            turn.timing.as_ref().map(|t| &t.written),
                                        );
                                    }
                                }
                            }
                        }
                        TranslatorEvent::InputTranscription {
                            text,
                            language_code,
                            finished,
                            ..
                        } => {
                            let changed = merge_transcription_fragment(
                                &mut turn.input_buf,
                                &mut turn.input_finished,
                                &text,
                                finished,
                            );
                            if changed && !turn.input_buf.is_empty() {
                                (self.on_event)(SessionEvent::TranscriptUpdate {
                                    turn_gen: tg,
                                    is_input: true,
                                    text: turn.input_buf.clone(),
                                    language_code,
                                    finished: turn.input_finished,
                                });
                            }
                        }
                        TranslatorEvent::OutputTranscription {
                            text,
                            language_code,
                            finished,
                            ..
                        } => {
                            let changed = merge_transcription_fragment(
                                &mut turn.output_buf,
                                &mut turn.output_finished,
                                &text,
                                finished,
                            );
                            if changed && !turn.output_buf.is_empty() {
                                (self.on_event)(SessionEvent::TranscriptUpdate {
                                    turn_gen: tg,
                                    is_input: false,
                                    text: turn.output_buf.clone(),
                                    language_code,
                                    finished: turn.output_finished,
                                });
                            }
                        }
                        TranslatorEvent::TurnComplete { .. } => {
                            if let TargetTurn::Draining(_) = target_loc {
                                turn.complete("服务端完成", self.stage.as_ref());
                            }
                        }
                        TranslatorEvent::Disconnected { reason, .. } => match target_loc {
                            TargetTurn::Draining(idx) => {
                                self.tail_fault = Some((idx, reason, false));
                                return false;
                            }
                            TargetTurn::Active => {
                                disconnected_active_reason = Some(reason);
                            }
                        },
                        _ => {}
                    }
                }

                if let Some(reason) = disconnected_active_reason {
                    self.fault = Some((reason, false));
                    return false;
                }
            }
        }
        true
    }
}
