use super::{
    flush_turn_to_output, mpsc, oneshot, Actor, AiClientConfig, AiError, Capture, CoreAction,
    CoreEvent, Duration, ForceReleaseReason, Future, Instant, Output, PlaybackEnd, PreconnectReady,
    PreconnectResult, SessionConfig, SessionEvent, SessionTranslator, SourceLangDeliveryMode,
    TaggedServerEvent, TransportState,
};

pub(super) enum StartupEvent<R> {
    Command(Option<super::SessionCommand>),
    Complete(R),
}

pub(super) async fn startup_event<R>(
    mut attempt: std::pin::Pin<&mut impl Future<Output = R>>,
    outcome: &mut Option<R>,
    rx_cmd: &mut mpsc::Receiver<super::SessionCommand>,
    devices: &mut impl super::DeviceSource,
    injected: bool,
    startup_snapshot: &mut Option<crate::devices::DeviceSnapshot>,
) -> Result<StartupEvent<R>, super::RuntimeError> {
    loop {
        tokio::select! {
            biased;
            command = rx_cmd.recv() => return Ok(StartupEvent::Command(command)),
            () = std::future::ready(()), if outcome.is_some() => return Ok(StartupEvent::Complete(outcome.take().ok_or(AiError::Closed)?)),
            snapshot = devices.observations().recv(), if !injected => {
                *startup_snapshot = Some(snapshot.ok_or_else(|| super::RuntimeError::Audio("device observer stopped".into()))?);
            }
            result = attempt.as_mut(), if outcome.is_none() => {
                *outcome = Some(result);
            }
        };
    }
}

pub(super) fn forward_server_events(
    client: &mut impl SessionTranslator,
    lang_ver: u64,
    tx_events: &mpsc::Sender<TaggedServerEvent>,
) {
    let conn_gen = client.conn_gen();
    if let Some(mut rx) = client.take_event_receiver() {
        let tx = tx_events.clone();
        tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                if tx
                    .send(TaggedServerEvent {
                        conn_gen,
                        lang_ver,
                        event: ev,
                    })
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
    }
}

pub(super) type PreconnectReceiver<T> =
    oneshot::Receiver<Result<PreconnectReady<T>, (u64, String)>>;

pub(super) fn spawn_preconnect_task<T: SessionTranslator + 'static>(
    conn_gen: u64,
    lang: String,
    lang_ver: u64,
    connection: impl Future<Output = Result<(T, SourceLangDeliveryMode), AiError>> + Send + 'static,
) -> PreconnectReceiver<T> {
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        let res = connection
            .await
            .map(|(client, _mode)| PreconnectReady {
                conn_gen,
                lang,
                lang_ver,
                client,
                connected_at: Instant::now(),
            })
            .map_err(|e| (conn_gen, e.to_string()));
        if let Err(Ok(ready)) = tx.send(res) {
            ready.client.close_connection(ready.conn_gen);
        }
    });
    rx
}

pub(super) fn client_config(config: &SessionConfig, lang: &str) -> AiClientConfig {
    AiClientConfig {
        voice_name: config.voice_name.clone(),
        provider: config.provider,
        model: config.model_id.clone(),
        endpoint_url: config.endpoint_url.clone(),
        source_language: config.source_lang.clone(),
        system_prompt: config.system_prompt.clone(),
        terms_prompt: config.terms_prompt.clone(),
        ..AiClientConfig::for_pipeline(
            config.pipeline,
            lang,
            config.pipeline.default_endpointing_mode(),
        )
    }
}
impl<T: SessionTranslator, F: FnMut(SessionEvent), I: Capture> Actor<T, F, I> {
    pub(super) async fn handle_preconnect(
        &mut self,
        pre_res: PreconnectResult<T>,
        lang_ver: u64,
        tx_srv: &mpsc::Sender<TaggedServerEvent>,
        ptt_is_down: bool,
        playback: Option<&impl Output>,
        accumulate_conn_usage: &mut impl FnMut(&T),
    ) -> bool {
        let waiting_active = self
            .active_turn
            .as_ref()
            .is_some_and(|t| t.client.is_none());
        let waiting_tail = self.draining_turns.iter().position(|t| t.client.is_none());
        let waiting = waiting_active
            || (self.sm.state() == TransportState::Ready && self.ready_client.is_none());
        match pre_res {
            Ok(Ok(mut ready)) if ready.lang == self.current_lang && ready.lang_ver == lang_ver => {
                if self
                    .refresh_input(ptt_is_down, Some(&ready), playback, accumulate_conn_usage)
                    .is_none()
                {
                    return false;
                }
                forward_server_events(&mut ready.client, lang_ver, tx_srv);
                self.next_socket_loss = None;
                self.preconnect_failures = 0;
                self.next_preconnect_at = None;
                if self.sm.standby_conn_gen() == Some(ready.conn_gen) {
                    let recovering = matches!(
                        self.sm.state(),
                        TransportState::OfflineMuted | TransportState::PassthroughIdle
                    );
                    let promo_actions = self.sm.handle_event(
                        CoreEvent::StandbySetupComplete {
                            conn_gen: ready.conn_gen,
                            lang_ver: ready.lang_ver,
                        },
                        self.session_start.elapsed(),
                    );
                    if promo_actions
                        .iter()
                        .any(|a| matches!(a, CoreAction::DiscardPendingAudio))
                    {
                        self.fault = Some(("pending speech cancelled".into(), false));
                        ready.client.close_connection(ready.conn_gen);
                        return false;
                    }
                    if promo_actions
                        .iter()
                        .any(|a| matches!(a, CoreAction::StateChanged(_)))
                    {
                        self.state_transitions
                            .push(self.sm.state().canonical_label().to_string());
                        if recovering && self.sm.state() == TransportState::Ready {
                            (self.on_event)(SessionEvent::ConnectionRecovered {
                                state: self.sm.state(),
                            });
                        }
                        (self.on_event)(SessionEvent::LanguageReady {
                            target_lang: self.current_lang.clone(),
                            state: self.sm.state(),
                        });
                    }
                }
                if let Some(t) = self.active_turn.as_mut().filter(|t| t.client.is_none()) {
                    if !t
                        .attach_client(ready.conn_gen, ready.connected_at, ready.client)
                        .await
                    {
                        self.fault = Some(("initial audio flush failed".into(), true));
                        return false;
                    }
                } else if let Some((idx, t)) = self
                    .draining_turns
                    .iter_mut()
                    .enumerate()
                    .find(|(_, t)| t.client.is_none())
                {
                    let ok = t
                        .attach_client(ready.conn_gen, ready.connected_at, ready.client)
                        .await;
                    if !ok {
                        self.tail_fault = Some((idx, "tail attach failed".into(), true));
                        return false;
                    }
                    if !self.needs_tail_silence_flush && !t.tail_end_turn_sent {
                        t.tail_silence_chunks_remaining = 0;
                        if !t.end_turn().await {
                            self.tail_fault = Some((idx, "tail end failed".into(), true));
                            return false;
                        }
                    }
                } else {
                    self.ready_client = Some((ready.conn_gen, ready.client, ready.connected_at));
                }
            }
            Ok(Ok(obsolete)) => {
                obsolete.client.close_connection(obsolete.conn_gen);
            }
            Ok(Err((failed_cg, err))) => {
                self.preconnect_failures = self.preconnect_failures.saturating_add(1);
                let shift = self.preconnect_failures.saturating_sub(1).min(6);
                let backoff = Duration::from_millis(500u64.saturating_mul(1u64 << shift))
                    .min(Duration::from_secs(30));
                self.next_preconnect_at = Some(Instant::now() + backoff);
                if self.sm.standby_conn_gen() == Some(failed_cg) {
                    let _ = self.sm.handle_event(
                        CoreEvent::ConnectionLost {
                            conn_gen: failed_cg,
                            reason: err.clone(),
                        },
                        self.session_start.elapsed(),
                    );
                }
                if waiting {
                    self.fault = Some((err, false));
                    return false;
                }
                if let Some(idx) = waiting_tail {
                    self.tail_fault = Some((idx, err, false));
                    return false;
                }
                tracing::warn!(
                    error = %err,
                    backoff_ms = backoff.as_millis() as u64,
                    "background pre-connect failed; backing off"
                );
                if self.ready_client.is_none()
                    && matches!(
                        self.sm.state(),
                        TransportState::Translating | TransportState::Tail
                    )
                {
                    self.next_socket_loss = Some(err);
                }
            }
            Err(_) if waiting => {
                self.fault = Some(("connection task stopped".into(), false));
                return false;
            }
            Err(_) => {
                if let Some(idx) = waiting_tail {
                    self.tail_fault = Some((idx, "connection task stopped".into(), false));
                    return false;
                }
                if self.ready_client.is_none()
                    && matches!(
                        self.sm.state(),
                        TransportState::Translating | TransportState::Tail
                    )
                {
                    self.next_socket_loss = Some("connection task stopped".into());
                }
            }
        }
        true
    }
    pub(super) fn handle_faults(
        &mut self,
        playback: Option<&impl Output>,
        mut accumulate_conn_usage: impl FnMut(&T),
    ) {
        if let Some((idx, reason, backpressure)) = self.tail_fault.take() {
            let tg = self.draining_turns[idx].turn_gen;
            if tg == self.sm.active_turn_gen() {
                self.fault = Some((reason, backpressure));
            } else {
                if let Some(output) = playback.filter(|_| {
                    self.stage
                        .as_ref()
                        .is_some_and(crate::VoiceStage::streaming)
                }) {
                    self.cancel_voice(tg, output);
                }
                if let Some(mut turn) = self.draining_turns.remove(idx) {
                    turn.cancel(&mut accumulate_conn_usage);
                }
                (self.on_event)(SessionEvent::DrainingTurnDisconnected {
                    turn_gen: tg,
                    reason,
                });
                if let Some(output) = playback.filter(|_| {
                    !self
                        .stage
                        .as_ref()
                        .is_some_and(crate::VoiceStage::streaming)
                }) {
                    if self.playback_queue.head_turn_gen() == Some(tg) {
                        output.flush_barge_in();
                    }
                    flush_turn_to_output(
                        tg,
                        PlaybackEnd::Cancel,
                        &mut self.timings,
                        self.window,
                        &mut self.playback_queue,
                        output,
                        &mut self.on_event,
                    );
                }
                self.sm.handle_event(
                    CoreEvent::TailRenderConfirmed { turn_gen: tg },
                    self.session_start.elapsed(),
                );
            }
        }
        if let Some((reason, backpressure_timeout)) = self.fault.take() {
            self.next_socket_loss = None;
            self.sm.safety_gate().sync_force_close_all();
            if let Some(cap) = &mut self.mic_capture {
                cap.cancel();
            }
            if let Some(output) = playback {
                output.flush_barge_in();
            }
            self.playback_queue.clear_all();
            self.timings
                .resolve(None, None, self.window, &mut self.on_event);
            self.final_hw_drain = None;
            self.preroll.reset_idle();
            if let Some(conn_gen) = self.sm.active_conn_gen() {
                self.sm.handle_event(
                    CoreEvent::ConnectionLost {
                        conn_gen,
                        reason: reason.clone(),
                    },
                    self.session_start.elapsed(),
                );
            } else {
                self.sm
                    .force_release_ptt(ForceReleaseReason::LostKeyUp, self.session_start.elapsed());
            }
            for mut turn in self
                .active_turn
                .take()
                .into_iter()
                .chain(self.draining_turns.drain(..))
            {
                if let Some(stage) = &self.stage {
                    stage.cancel_turn(turn.turn_gen);
                }
                turn.cancel(&mut accumulate_conn_usage);
            }
            self.state_transitions
                .push(self.sm.state().canonical_label().to_string());
            (self.on_event)(SessionEvent::ConnectionDegraded {
                state: self.sm.state(),
                reason,
                backpressure_timeout,
            });
        }
    }
}
