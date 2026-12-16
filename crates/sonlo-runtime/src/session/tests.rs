use super::*;

/// [TC-RT-L0-001]
#[test]
fn comfort_flush_chunk_is_deterministic_inaudible_and_exact_20ms_frame() {
    let a = comfort_flush_chunk_20ms(0);
    let b = comfort_flush_chunk_20ms(0);
    let c = comfort_flush_chunk_20ms(1);
    assert_eq!(a.len(), PTT_TICK_SAMPLES_16K);
    assert_eq!(a, b);
    assert_ne!(a, c);
    assert!(a.iter().all(|&s| (-1..=2).contains(&s)));
    assert!(PttInputMode::Hold.label().contains("HOLD"));
    assert!(PttInputMode::Toggle.label().contains("TOGGLE"));
}

mod server;

#[derive(Default)]
pub(super) struct Recording {
    pub(super) pending: std::rc::Rc<std::cell::RefCell<Vec<i16>>>,
    pub(super) next_press: Option<mpsc::Sender<SessionCommand>>,
    pub(super) release: Option<std::sync::mpsc::Sender<()>>,
}

pub(super) struct SessionOutput<O>(
    pub(super) O,
    pub(super) std::rc::Rc<std::cell::RefCell<Vec<i16>>>,
    pub(super) std::cell::RefCell<Option<mpsc::Sender<SessionCommand>>>,
);

impl<O: Output> Output for SessionOutput<O> {
    fn writer_id(&self) -> Option<u32> {
        self.0.writer_id()
    }
    fn failed(&self) -> bool {
        self.0.failed()
    }
    fn route(&self) -> &str {
        self.0.route()
    }
    fn monitors_speakers(&self) -> bool {
        self.0.monitors_speakers()
    }
    fn mark_turn_draining(&self) {
        self.0.mark_turn_draining();
    }
    fn is_drained(&self) -> bool {
        self.0.is_drained()
    }
    fn wait_for_drain(&self, wait: Duration) {
        self.0.wait_for_drain(wait);
    }
    fn stats(&self) -> StreamingPipelineStats {
        self.0.stats()
    }
    fn push_f32_mono(&self, samples: &[f32], rate: u32) {
        self.0.push_f32_mono(samples, rate);
    }
    fn push_raw(&self, samples: &[f32], rate: u32) -> bool {
        self.0.push_raw(samples, rate)
    }
    fn push_pcm24k_mono(&self, pcm: &[i16]) {
        self.1.borrow_mut().extend_from_slice(pcm);
        self.0.push_pcm24k_mono(pcm);
    }

    fn finish_turn_boundary(&self, pause_ms: u32) {
        self.0.finish_turn_boundary(pause_ms);
        if let Some(tx) = self.2.borrow_mut().take() {
            assert_eq!(*self.1.borrow(), [101, 102, 201, 202]);
            tx.try_send(SessionCommand::PttDown).expect("next press");
        }
    }

    fn flush_barge_in(&self) {
        self.1.borrow_mut().clear();
        self.0.flush_barge_in();
    }
}

use crate::{VoiceError, VoiceLimits, VoiceProcessor};
use std::sync::{mpsc as sync, Arc, Mutex};
use tokio::sync::Notify;

struct Convert {
    finish_gate: Option<(Arc<Notify>, sync::Receiver<()>)>,
    fail: Option<sync::Sender<()>>,
}

impl VoiceProcessor for Convert {
    fn process(&mut self, pcm: &[i16]) -> Result<Vec<i16>, VoiceError> {
        assert_eq!(pcm.len(), 2400);
        if let Some(failed) = &self.fail {
            failed.send(()).expect("record conversion failure");
            return Err(VoiceError);
        }
        Ok(vec![101, 102])
    }

    fn finish(&mut self) -> Result<Vec<i16>, VoiceError> {
        if let Some((started, release)) = self.finish_gate.take() {
            started.notify_one();
            assert_eq!(
                release.recv_timeout(Duration::from_secs(3)),
                Err(sync::RecvTimeoutError::Disconnected)
            );
        }
        Ok(vec![201, 202])
    }
}

async fn buffered_playback(close_on_finish: bool) -> (Vec<i16>, bool) {
    let (tx, rx) = mpsc::channel(16);
    let started = Arc::new(Notify::new());
    let url = server::spawn_controlled_server(
        Some(tx.clone()),
        true,
        true,
        close_on_finish.then(|| started.clone()),
        None,
    )
    .await;
    let (release, wait) = sync::channel();
    let recording = Recording {
        release: close_on_finish.then_some(release),
        next_press: (!close_on_finish).then(|| tx.clone()),
        ..Recording::default()
    };
    let pending = recording.pending.clone();
    let (failure, failed) = sync::channel();
    let first = Mutex::new(Some(Convert {
        finish_gate: close_on_finish.then_some((started, wait)),
        fail: None,
    }));
    let stage = VoiceStage::new(
        move || {
            Ok(Box::new(first.lock().expect("processor").take().unwrap_or(
                Convert {
                    finish_gate: None,
                    fail: Some(failure.clone()),
                },
            )))
        },
        VoiceLimits {
            timeout: Duration::from_secs(5),
            ..VoiceLimits::default()
        },
    );
    let turns = if close_on_finish { 1 } else { 2 };
    let mut disconnected = false;
    let mut samples = None;
    let on_event = |event| match event {
        SessionEvent::StartupReady(_) => tx.try_send(SessionCommand::PttDown).expect("press"),
        SessionEvent::DrainingTurnDisconnected { .. } => disconnected = true,
        SessionEvent::TurnCompleted {
            turns_completed, ..
        } if turns_completed == turns => {
            samples = Some(pending.borrow().clone());
        }
        _ => {}
    };
    let report = tokio::time::timeout(
        Duration::from_secs(12),
        Box::pin(run_actor(
            SessionConfig {
                pipeline: sonlo_ai::TranslationPipeline::LivePrompt,
                ..server::mock_session_config(url, Some(turns))
            },
            rx,
            on_event,
            SystemDevices::new(load_device_manifest().unwrap()),
            AiLiveClient::connect_ready,
            Some(stage),
            (None, recording),
        )),
    )
    .await
    .expect("bounded session")
    .expect("offline session");
    assert_eq!(report.turns_completed, turns);
    assert_eq!(failed.try_recv().is_ok(), !close_on_finish);
    assert!(pending.borrow().is_empty(), "stop must purge playback");
    (samples.expect("playback before stop"), disconnected)
}

/// [TC-RT-021] A normal close during finish preserves converted PCM and its tail.
#[tokio::test]
async fn voice_stage_disconnect_after_completion_preserves_tail() {
    assert_eq!(
        buffered_playback(true).await,
        (vec![101, 102, 201, 202], false)
    );
}

/// [TC-RT-022] The virtual consumer has not read the previous turn when conversion fails.
#[tokio::test]
async fn voice_stage_next_turn_failure_preserves_pending_audio() {
    assert_eq!(
        buffered_playback(false).await,
        (vec![101, 102, 201, 202], false)
    );
}

/// [TC-RT-114] A preset and the default voice never inspect or launch X-VC.
#[tokio::test]
async fn ordinary_sessions_skip_personal_runtime() {
    for voice_name in [
        None,
        Some(sonlo_ai::GeminiVoice::new("Kore").expect("voice")),
    ] {
        let (tx, rx) = mpsc::channel(8);
        let url = server::spawn_controlled_server(None, true, true, None, None).await;
        let cfg = SessionConfig {
            voice_name,
            pipeline: sonlo_ai::TranslationPipeline::LivePrompt,
            ..server::mock_session_config(url, None)
        };
        let mut started = false;
        tokio::time::timeout(
            Duration::from_secs(4),
            run_session(cfg, rx, |ev| {
                if matches!(ev, SessionEvent::StartupReady(_)) {
                    started = true;
                    tx.try_send(SessionCommand::Stop).expect("stop");
                }
            }),
        )
        .await
        .expect("bounded")
        .expect("session");
        assert!(started);
        assert_eq!(
            crate::xvc::RUNTIME_ACCESSES.load(std::sync::atomic::Ordering::Relaxed),
            0
        );
    }
}

mod follower {
    use super::*;
    use crate::xvc::{Frame, VoiceWorkerTransport, WorkerSupervisor};
    use ringbuf::{traits::Split, HeapRb};
    use sonlo_audio::playback::{
        push_tagged_slice, PlaybackBlock, PlaybackCancelTable, PlaybackTag, PushOutcome,
        TaggedPlaybackConsumer,
    };
    use std::{cell::RefCell, sync::OnceLock};

    struct IdleWorker;
    impl VoiceWorkerTransport for IdleWorker {
        fn send(&mut self, _: &Frame) -> impl Future<Output = Result<(), WorkerFault>> + Send {
            std::future::ready(Ok(()))
        }
        async fn recv(&mut self) -> Result<Frame, WorkerFault> {
            std::future::pending().await
        }
        async fn kill(&mut self) {}
    }

    struct RingOutput {
        table: Arc<PlaybackCancelTable>,
        producer: RefCell<ringbuf::HeapProd<PlaybackBlock>>,
        finished: RefCell<Vec<PlaybackTag>>,
        reject_finish: bool,
    }
    impl Output for RingOutput {
        fn push_turn_pcm24k_observed(
            &self,
            tag: PlaybackTag,
            pcm: &[i16],
            _: Option<&OnceLock<Instant>>,
        ) -> PushOutcome {
            let samples: Vec<_> = pcm.iter().copied().map(f32::from).collect();
            push_tagged_slice(&mut self.producer.borrow_mut(), &self.table, tag, &samples).1
        }
        fn finish_tagged_turn_observed(
            &self,
            tag: PlaybackTag,
            _: u32,
            _: Option<&OnceLock<Instant>>,
        ) -> PushOutcome {
            self.finished.borrow_mut().push(tag);
            if self.reject_finish && tag.turn_gen == 2 {
                PushOutcome::Full
            } else {
                PushOutcome::Accepted
            }
        }
        fn cancel_tagged_turn(&self, tag: PlaybackTag) {
            self.table.cancel_tag(tag);
        }
        fn writer_id(&self) -> Option<u32> {
            None
        }
        fn failed(&self) -> bool {
            false
        }
        fn route(&self) -> &'static str {
            "ring"
        }
        fn push_pcm24k_mono(&self, _: &[i16]) {
            panic!("untagged audio")
        }
        fn push_f32_mono(&self, _: &[f32], _: u32) {
            unreachable!()
        }
        fn finish_turn_boundary(&self, _: u32) {
            panic!("untagged finish")
        }
        fn mark_turn_draining(&self) {}
        fn flush_barge_in(&self) {
            panic!("global flush")
        }
        fn is_drained(&self) -> bool {
            false
        }
        fn wait_for_drain(&self, _: Duration) {
            unreachable!()
        }
        fn stats(&self) -> StreamingPipelineStats {
            unreachable!()
        }
    }

    fn exercise_follower(completed: bool, capacity: usize, reject_finish: bool) {
        let table = Arc::new(PlaybackCancelTable::new());
        let (producer, consumer) = HeapRb::new(capacity).split();
        let mut consumer = TaggedPlaybackConsumer::new(consumer, table.clone());
        let output = RingOutput {
            table: table.clone(),
            producer: producer.into(),
            finished: RefCell::default(),
            reject_finish,
        };
        let sm = CoreStateMachine::new();
        let gate = sm.safety_gate();
        let (s, c) = gate.snapshot_gens();
        gate.try_open_gate(s, c, true, OutputGateMode::Translated)
            .unwrap();
        let stage = VoiceStage::from_worker(
            WorkerSupervisor {
                transport: IdleWorker,
            },
            crate::voice_stage::StepTier::default(),
        );
        let faults = RefCell::new(Vec::new());
        let mut actor: Actor<AiLiveClient, _, <SystemDevices as DeviceSource>::Input> = Actor {
            sm,
            session_start: Instant::now(),
            on_event: |event| {
                if let SessionEvent::VoiceTurnFaulted { turn_gen, reason } = event {
                    faults.borrow_mut().push((turn_gen, reason));
                }
            },
            state_transitions: vec![],
            ready_client: None,
            preconnect_failures: 0,
            next_preconnect_at: None,
            current_lang: "en".into(),
            stage: Some(stage),
            window: Duration::ZERO,
            timings: TurnTimingTracker::default(),
            playback_queue: audio::PlaybackQueue::default(),
            active_turn: None,
            draining_turns: VecDeque::new(),
            final_hw_drain: None,
            turns_completed: 0,
            all_input_transcripts: vec![],
            all_output_transcripts: vec![],
            fault: None,
            next_socket_loss: None,
            tail_fault: None,
            mic_capture: None,
            binding: InputBinding::Default,
            manifest: load_device_manifest().unwrap(),
            preroll: RollingPreRollEngine::new(PreRollConfig::default_16k()),
            input_lost: false,
            audio_error: None,
            press_seq: 0,
            speech_confirmed_notified: false,
            needs_tail_silence_flush: false,
            system_capture: false,
        };
        let mut config = server::mock_session_config(String::new(), None);
        config.dump_audio_dir = Some(std::env::temp_dir());
        let tags = [table.allocate_slot(1), table.allocate_slot(2)];
        for tag in tags {
            let id = tag.turn_gen;
            actor.playback_queue.enqueue_turn(id);
            let mut turn = TurnSession::new(id, None, actor.stage.as_ref());
            turn.tag = Some(tag);
            actor.draining_turns.push_back(turn);
            actor.handle_voice_event(
                VoiceStageEvent::Audio(id, vec![id as i16]),
                &output,
                &config,
            );
        }
        assert!(
            faults.borrow().is_empty(),
            "unexpected faults {:?}",
            faults.borrow()
        );
        assert_eq!(actor.playback_queue.buffered_chunks_for(2), 1);
        assert_eq!(actor.draining_turns[1].dump_out_24k, [2]);
        config.dump_audio_dir = None;
        if completed {
            actor.draining_turns[1].completion = Some("done");
            actor.handle_voice_event(VoiceStageEvent::Drained(2), &output, &config);
            actor.render_turns(&output, &config, &mut |_| {});
            assert_eq!(actor.draining_turns.len(), 1);
        }
        actor.draining_turns[0].completion = Some("done");
        actor.handle_voice_event(VoiceStageEvent::Drained(1), &output, &config);
        actor.render_turns(&output, &config, &mut |_| {});
        if completed && capacity > 1 {
            assert_eq!(*output.finished.borrow(), tags);
        } else {
            assert_eq!(*output.finished.borrow(), [tags[0]]);
        }
        if capacity == 1 || reject_finish {
            assert_eq!(*faults.borrow(), [(2, TurnFault::PlaybackFull)]);
            assert!(!table.is_live(tags[1]));
            assert!(actor.playback_queue.is_empty());
            if !completed {
                assert!(actor.draining_turns[0].voice_pending.is_none());
            }
        } else {
            assert!(faults.borrow().is_empty());
            assert_eq!(consumer.available_live_samples(8), 2);
            if !completed {
                assert_eq!(actor.draining_turns[0].dump_out_24k, [2]);
                actor.cancel_voice(2, &output);
            }
        }
        assert_eq!(consumer.try_pop_live_sample(), Some(1.0));
        if completed && !reject_finish && capacity > 1 {
            assert_eq!(consumer.try_pop_live_sample(), Some(2.0));
        }
        assert_eq!(consumer.try_pop_live_sample(), None);
    }

    /// [TC-RT-123]
    #[tokio::test]
    async fn follower_audio_unblocks_with_selective_cancellation() {
        exercise_follower(false, 2, false);
        exercise_follower(true, 2, false);
    }

    /// [TC-RT-124]
    #[tokio::test]
    async fn follower_output_rejection_faults_only_follower() {
        exercise_follower(false, 1, false);
        exercise_follower(true, 2, true);
    }
}
