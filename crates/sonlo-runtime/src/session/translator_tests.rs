use super::*;
use sonlo_core::traits::EndpointingMode;
use std::sync::Mutex;

#[derive(Default)]
struct Activity {
    started: Option<u64>,
    heard_pcm: bool,
    ended: bool,
    invalidated: Option<(u64, u64)>,
}

struct Peer {
    conn: u64,
    language: String,
    activity: Mutex<Activity>,
    events: mpsc::Sender<TranslatorEvent>,
    receiver: Option<mpsc::Receiver<TranslatorEvent>>,
    commands: mpsc::Sender<SessionCommand>,
    cancel: bool,
    closed: mpsc::UnboundedSender<Activity>,
}

impl RealtimeTranslator for Peer {
    fn endpointing_mode(&self) -> EndpointingMode {
        EndpointingMode::ManualActivity
    }

    fn invalidate_turn(&self, conn_gen: u64, turn_gen: u64) {
        self.activity.lock().unwrap().invalidated = Some((conn_gen, turn_gen));
        self.reply(turn_gen);
    }

    fn close_connection(&self, conn_gen: u64) {
        assert_eq!(conn_gen, self.conn);
        let activity = std::mem::take(&mut *self.activity.lock().unwrap());
        if let Some(turn) = activity.started {
            if self.cancel {
                assert_eq!(activity.invalidated, Some((self.conn, turn)));
            }
            self.closed.send(activity).unwrap();
        }
    }
}

impl Peer {
    fn reply(&self, turn_gen: u64) {
        self.events
            .try_send(TranslatorEvent::OutputTranscription {
                conn_gen: self.conn,
                turn_gen,
                audio_offset_ms: None,
                text: format!("translated to {}", self.language),
                language_code: Some(self.language.clone()),
                finished: true,
            })
            .unwrap();
    }
}

impl SessionTranslator for Peer {
    fn conn_gen(&self) -> u64 {
        self.conn
    }
    fn usage_metrics(&self) -> SessionUsageMetrics {
        SessionUsageMetrics::new(self.conn)
    }
    fn take_event_receiver(&mut self) -> Option<mpsc::Receiver<TranslatorEvent>> {
        self.receiver.take()
    }
    fn start_turn(&self, turn_gen: u64) -> impl Future<Output = Result<(), AiError>> {
        self.activity.lock().unwrap().started = Some(turn_gen);
        std::future::ready(Ok(()))
    }
    fn send_pcm16_chunk(
        &self,
        turn_gen: u64,
        pcm: &[i16],
    ) -> impl Future<Output = Result<(), AiError>> {
        let mut activity = self.activity.lock().unwrap();
        assert_eq!(activity.started, Some(turn_gen));
        if !activity.heard_pcm && !pcm.is_empty() {
            activity.heard_pcm = true;
            self.commands
                .try_send(if self.cancel {
                    SessionCommand::ScreenLock
                } else {
                    SessionCommand::PttUp
                })
                .unwrap();
        }
        std::future::ready(Ok(()))
    }
    fn end_turn(&self, turn_gen: u64) -> impl Future<Output = Result<(), AiError>> {
        let mut activity = self.activity.lock().unwrap();
        assert_eq!(activity.started, Some(turn_gen));
        assert!(activity.heard_pcm);
        activity.ended = true;
        self.reply(turn_gen);
        self.events
            .try_send(TranslatorEvent::TurnComplete {
                conn_gen: self.conn,
                turn_gen,
            })
            .unwrap();
        std::future::ready(Ok(()))
    }
}

async fn exercise(language: &str, cancel: bool) {
    let config = SessionConfig {
        backup_pipeline: None,
        offline_voice_policy: sonlo_core::OfflineVoicePolicy::Mute,
        provider: AiProviderKind::CustomLiveWs,
        voice_name: None,
        pipeline: TranslationPipeline::LiveTranslate,
        system_prompt: None,
        terms_prompt: None,
        model_id: "mock-live-model".into(),
        endpoint_url: "invalid offline endpoint".into(),
        api_key: Zeroizing::new("mock-local-key".into()),
        credential_source: "mock-local".into(),
        target_lang: "en".into(),
        source_lang: Some("zh-CN".into()),
        input_source: SessionInputSource::SyntheticMockVoice,
        aec_config: AecConfig::default(),
        dump_audio_dir: None,
        mock_local: true,
        monitor_speakers: false,
        mode: PttInputMode::Hold,
        hold_timeout_ms: 550,
        auto_exit_after_turns: Some(1),
    };
    let (commands, rx) = mpsc::channel(8);
    let (closed, mut receipts) = mpsc::unbounded_channel();
    let mut outputs = Vec::new();
    let mut active = None;
    let session = run_actor(
        config,
        rx,
        |event| match event {
            SessionEvent::StartupReady(_) if language != "en" => commands
                .try_send(SessionCommand::SetTargetLanguage(language.into()))
                .unwrap(),
            SessionEvent::StartupReady(_) | SessionEvent::LanguageReady { .. } => {
                commands.try_send(SessionCommand::PttDown).unwrap();
            }
            SessionEvent::StateChanged {
                turn_gen: Some(turn),
                ..
            } => active = Some(turn),
            SessionEvent::TranscriptUpdate {
                is_input: false,
                text,
                ..
            } => outputs.push(text),
            SessionEvent::ScreenLockForcedRelease { .. } => {
                commands.try_send(SessionCommand::Stop).unwrap();
            }
            _ => {}
        },
        SystemDevices::new(load_device_manifest().unwrap()),
        |conn, _, _, cfg, _| {
            let (events, receiver) = mpsc::channel(4);
            let peer = Peer {
                conn,
                language: cfg.target_language,
                activity: Mutex::default(),
                events,
                receiver: Some(receiver),
                commands: commands.clone(),
                cancel,
                closed: closed.clone(),
            };
            std::future::ready(Ok((peer, SourceLangDeliveryMode::AutoDetect)))
        },
        None,
        Default::default(),
    );
    let result = tokio::time::timeout(Duration::from_secs(6), session)
        .await
        .unwrap();
    assert!(
        result.is_ok(),
        "offline translation failed: {:?}",
        result.err()
    );
    let report = result.unwrap();
    let activity = receipts.try_recv().expect("closed active translation");
    assert!(activity.heard_pcm);
    assert_eq!(activity.started, active);
    assert_eq!(report.target_lang, language);
    if cancel {
        assert!(!activity.ended);
        assert!(outputs.is_empty());
        assert!(report.output_transcripts.is_empty());
        assert_eq!(report.turns_completed, 0);
    } else {
        assert!(activity.ended);
        assert_eq!(activity.invalidated, None);
        assert_eq!(outputs, [format!("translated to {language}")]);
        assert_eq!(report.output_transcripts, outputs);
        assert_eq!(report.turns_completed, 1);
    }
}

/// [TC-RT-008]
#[tokio::test]
async fn session_spoken_turn_reports_peer_translation() {
    exercise("en", false).await;
}

/// [TC-RT-009]
#[tokio::test]
async fn session_screen_lock_invalidates_active_translation_before_close() {
    exercise("ja", true).await;
}

/// [TC-RT-010]
#[tokio::test]
async fn session_language_switch_translates_with_standby_peer() {
    exercise("ja", false).await;
}
