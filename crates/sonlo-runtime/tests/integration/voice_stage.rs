use super::{mock_session_config, spawn_controlled_server};
use sonlo_audio::wav::read_pcm16_wav;
use sonlo_runtime::{
    run_session, run_session_with_voice_stage, SessionCommand, SessionEvent, VoiceError,
    VoiceLimits, VoiceProcessor, VoiceStage,
};
use std::{
    path::PathBuf,
    sync::{mpsc, Mutex},
    time::Duration,
};

struct Dumps(PathBuf);
impl Drop for Dumps {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Convert {
    lock: Option<(
        tokio::sync::mpsc::Sender<SessionCommand>,
        mpsc::Receiver<()>,
    )>,
}

impl VoiceProcessor for Convert {
    fn process(&mut self, pcm: &[i16]) -> Result<Vec<i16>, VoiceError> {
        assert_eq!(pcm.len(), 2400);
        if let Some((tx, wait)) = self.lock.take() {
            tx.try_send(SessionCommand::ScreenLock)
                .expect("screen lock");
            wait.recv_timeout(Duration::from_secs(3)).expect("rearmed");
            return Ok(vec![909; 2400]);
        }
        Ok(vec![101; 480])
    }
    fn finish(&mut self) -> Result<Vec<i16>, VoiceError> {
        Ok(vec![202; 480])
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
    Bypass,
    Convert,
    Lock,
    Failure,
    LocalTimeout,
    PendingLanguage,
    NoAudio,
}

async fn exercise(case: Case) {
    let (tx, rx) = tokio::sync::mpsc::channel(16);
    let setup = std::sync::Arc::new(tokio::sync::Notify::new());
    let url = spawn_controlled_server(
        Some(tx.clone()),
        case != Case::LocalTimeout,
        case != Case::NoAudio,
        None,
        None,
    )
    .await;
    let url = if case == Case::PendingLanguage {
        gate_prompt_setup(url, setup.clone()).await
    } else {
        url
    };
    let mut config = mock_session_config(url, Some(1));
    config.pipeline = sonlo_ai::TranslationPipeline::LivePrompt;
    let path = std::env::temp_dir().join(format!("sonlo-voice-{}-{case:?}", std::process::id()));
    std::fs::create_dir(&path).expect("new dump directory");
    let dumps = Dumps(path);
    config.dump_audio_dir = Some(dumps.0.clone());
    let (release, wait) = mpsc::channel();
    let lock = Mutex::new((case == Case::Lock).then(|| (tx.clone(), wait)));
    let stage = VoiceStage::new(
        move || {
            if case == Case::Failure {
                return Err(VoiceError);
            }
            Ok(Box::new(Convert {
                lock: lock.lock().expect("lock").take(),
            }))
        },
        VoiceLimits {
            timeout: Duration::from_secs(5),
            ..VoiceLimits::default()
        },
    );
    let mut locked = false;
    let mut rearmed = false;
    let mut rejected = false;
    let on_event = |event| match event {
        SessionEvent::StartupReady(_) if case == Case::PendingLanguage => tx
            .try_send(SessionCommand::SetTargetLanguage("ja".into()))
            .expect("switch"),
        SessionEvent::StartupReady(_) => tx.try_send(SessionCommand::PttDown).expect("press"),
        SessionEvent::LanguageSwitching { target_lang, .. } => {
            assert_eq!(target_lang, "ja");
            tx.try_send(SessionCommand::PttDown)
                .expect("press during setup");
            tx.try_send(SessionCommand::CycleLanguage)
                .expect("switch while held");
        }
        SessionEvent::LanguageSwitchRejected { busy: true, .. } => {
            rejected = true;
            setup.notify_one();
        }
        SessionEvent::ScreenLockForcedRelease { .. } => {
            locked = true;
            tx.try_send(SessionCommand::PttDown).expect("press again");
        }
        SessionEvent::StateChanged { .. } if locked && !rearmed => {
            rearmed = true;
            release.send(()).expect("release stale processor");
        }
        _ => {}
    };
    let report = tokio::time::timeout(Duration::from_secs(9), async {
        if case == Case::Bypass {
            run_session(config, rx, on_event).await
        } else {
            run_session_with_voice_stage(config, rx, on_event, stage).await
        }
    })
    .await
    .expect("bounded session")
    .expect("mock session");
    assert_eq!(report.turns_completed, 1);
    assert_eq!(rearmed, case == Case::Lock);
    assert_eq!(rejected, case == Case::PendingLanguage);
    let mut outputs = Vec::new();
    let mut inputs = 0;
    for file in std::fs::read_dir(&dumps.0).expect("dumps") {
        let path = file.expect("file").path();
        if path.to_string_lossy().ends_with("_out_24k.wav") {
            outputs.push(read_pcm16_wav(path).expect("output"));
        } else {
            inputs += 1;
        }
    }
    assert_eq!(inputs, usize::from(case == Case::Bypass));
    match case {
        Case::Failure | Case::NoAudio => {
            assert!(outputs.is_empty());
            assert_eq!(report.audio_pipeline.pushed_output_samples, 0);
        }
        Case::Bypass => {
            let original = (0..2400)
                .map(|i| ((i as f32 * 0.08).sin() * 8000.0) as i16)
                .collect::<Vec<_>>();
            assert_eq!(outputs, vec![(24_000, original)]);
        }
        _ => {
            assert_eq!(
                outputs,
                vec![(24_000, [vec![101; 480], vec![202; 480]].concat())]
            );
            assert!(report.audio_pipeline.pushed_output_samples > 0);
            assert!(report.audio_pipeline.pushed_output_samples < 4800);
        }
    }
}

/// [TC-RT-018] Pressing during setup preserves conversion for the requested language.
#[tokio::test]
async fn voice_stage_pending_language_converts_after_setup() {
    exercise(Case::PendingLanguage).await;
}

/// [TC-RT-019] `TurnComplete` alone cannot produce a processor tail.
#[tokio::test]
async fn voice_stage_empty_completion_stays_silent() {
    exercise(Case::NoAudio).await;
}

/// [TC-RT-013] Direct playback preserves every sample.
#[tokio::test]
async fn voice_stage_bypass_preserves_original_pcm() {
    exercise(Case::Bypass).await;
}

/// [TC-RT-014] Server completion waits for converted audio and tail.
#[tokio::test]
async fn voice_stage_server_completion_includes_tail() {
    exercise(Case::Convert).await;
}

/// [TC-RT-015] No server completion still flushes conversion.
#[tokio::test]
async fn voice_stage_local_completion_includes_tail() {
    exercise(Case::LocalTimeout).await;
}

/// [TC-RT-016] Setup failure keeps the output silent.
#[tokio::test]
async fn voice_stage_factory_failure_suppresses_original() {
    exercise(Case::Failure).await;
}

/// [TC-RT-017] Re-arm while the old processor is still blocked.
#[tokio::test]
async fn voice_stage_lock_discards_inflight_and_recovers() {
    exercise(Case::Lock).await;
}

/// [TC-RT-106] Personal voice rejects preset, translation and fallback conflicts before connection.
#[tokio::test]
async fn voice_stage_conflicts_fail_before_connect() {
    use sonlo_ai::TranslationPipeline::{LivePrompt, LiveTranslate};
    for (pipeline, backup_pipeline, voice_name) in [
        (LiveTranslate, None, None),
        (LivePrompt, Some(LiveTranslate), None),
        (
            LivePrompt,
            None,
            Some(sonlo_ai::GeminiVoice::new("Kore").expect("voice")),
        ),
    ] {
        let config = sonlo_runtime::SessionConfig {
            pipeline,
            backup_pipeline,
            voice_name,
            ..mock_session_config(String::new(), Some(1))
        };
        let stage = VoiceStage::new(|| Err(VoiceError), VoiceLimits::default());
        let (_, rx) = tokio::sync::mpsc::channel(1);
        assert!(matches!(
            run_session_with_voice_stage(config, rx, |_| {}, stage).await,
            Err(sonlo_runtime::RuntimeError::Config(_))
        ));
    }
}

// The shared server checks LiveTranslate's translationConfig. LivePrompt carries the target in the instruction.
async fn gate_prompt_setup(upstream: String, gate: std::sync::Arc<tokio::sync::Notify>) -> String {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::{accept_async, connect_async};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("ws://{}/ws", listener.local_addr().expect("addr"));
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let gate = gate.clone();
            let upstream = upstream.clone();
            tokio::spawn(async move {
                let mut client = accept_async(stream).await.expect("accept");
                let Some(Ok(setup)) = client.next().await else {
                    return;
                };
                let japanese = setup.to_text().expect("setup").contains("Japanese (ja)");
                if japanese {
                    gate.notified().await;
                }
                let (mut server, _) = connect_async(upstream).await.expect("connect");
                server.send(setup).await.expect("forward");
                loop {
                    tokio::select! {
                        Some(Ok(msg))=client.next()=>{
                            if msg.is_text() && msg.to_text().expect("text").contains("realtimeInput"){assert!(japanese);}
                            if server.send(msg).await.is_err(){break;}
                        }
                        Some(Ok(msg))=server.next()=>if client.send(msg).await.is_err(){break;},
                        else=>break
                    }
                }
            });
        }
    });
    url
}
