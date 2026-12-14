use super::*;
use ringbuf::traits::{Producer, Split};
use ringbuf::{HeapProd, HeapRb};
use sonlo_audio::preroll::PreRollConfig;
use sonlo_core::state_machine::{CoreAction, CoreEvent, ModelConfigInput, PreflightInput};
use sonlo_core::types::{OutputGateMode, TransportState};
use std::cell::Cell;
use std::rc::Rc;

type Format = (u32, u16, u16);
const STEREO: Format = (48_000, 2, 32);
const MONO: Format = (16_000, 1, 16);

struct Source {
    current: (u64, Format),
    report: (u64, Format),
    active: Rc<Cell<bool>>,
    producer: HeapProd<f32>,
    fail_open: bool,
    fail_probe: bool,
}

impl MicCaptureSource for Source {
    type Format = Format;
    fn current(&self) -> (u64, Format) {
        self.current
    }
    fn observe(&self) -> Result<(u64, Format), SonloError> {
        if self.fail_probe {
            return Err(SonloError::Audio("probe".into()));
        }
        Ok(self.report)
    }
    fn reopen(mut self, expected: Format) -> Result<(Self, HeapCons<f32>), SonloError> {
        assert!(!self.active.get());
        if self.fail_open {
            return Err(SonloError::Audio("open".into()));
        }
        let (producer, consumer) = HeapRb::new(8192).split();
        self.producer = producer;
        self.current = (self.current.0 + 1, expected);
        self.report = self.current;
        Ok((self, consumer))
    }
    fn gate(&self, active: bool) {
        self.active.set(active);
    }
    fn rate(&self) -> u32 {
        self.current.1 .0
    }
}

fn setup() -> (MicInput<Source>, Rc<Cell<bool>>) {
    let (producer, consumer) = HeapRb::new(8192).split();
    let active = Rc::new(Cell::new(false));
    let source = Source {
        current: (1, STEREO),
        report: (1, STEREO),
        active: active.clone(),
        producer,
        fail_open: false,
        fail_probe: false,
    };
    (MicInput::new(source, consumer), active)
}

fn source(mic: &mut MicInput<Source>) -> &mut Source {
    mic.source.as_mut().expect("live microphone")
}

/// [TC-RT-L0-080]
#[test]
fn input_format_two_way_switch_matches_fresh_stream() {
    let (mut mic, gate) = setup();
    for (generation, format) in [(1, MONO), (2, STEREO)] {
        mic.set_capture_active(true);
        source(&mut mic).producer.push_slice(&[0.9; 79]);
        let _ = mic.read(false);
        source(&mut mic).producer.push_slice(&[0.8; 500]);
        source(&mut mic).report = (generation, format);
        assert!(mic.refresh(true).expect("hold"));
        assert!(!gate.get());
        assert_eq!(source(&mut mic).current.0, generation);
        assert!(mic.read(true).is_empty());
        mic.set_capture_active(true);
        assert!(!gate.get());
        assert!(mic.refresh(false).expect("release"));
        assert!(!gate.get());
        mic.set_capture_active(true);
        assert!(gate.get());
        let pcm: Vec<_> = (0..3007).map(|i| (i as f32 * 0.21).sin()).collect();
        source(&mut mic).producer.push_slice(&pcm);
        let mut fresh = StreamingMonoResampler::new(format.0, 16_000);
        let mut expected = fresh.push(&pcm);
        expected.extend(fresh.flush());
        assert!(!expected.is_empty());
        assert_eq!(mic.read(true), expected);
    }
}

/// [TC-RT-L0-081]
#[test]
fn input_format_idle_layout_changes_ignore_late_and_duplicate_reports() {
    let (mut mic, gate) = setup();
    for (generation, format) in [(1, (48_000, 1, 32)), (2, (48_000, 1, 16))] {
        source(&mut mic).report = (generation, format);
        assert!(mic.refresh(false).expect("idle"));
        assert!(!gate.get());
        assert_eq!(source(&mut mic).current, (generation + 1, format));
        mic.set_capture_active(true);
        for report in [(generation, STEREO), (generation + 1, format)] {
            source(&mut mic).report = report;
            assert!(!mic.refresh(true).expect("unchanged"));
            assert!(gate.get());
        }
        mic.set_capture_active(false);
    }
}

/// [TC-RT-L0-082]
#[test]
fn input_format_lock_then_idle_uses_latest_format_muted() {
    let (mut mic, gate) = setup();
    mic.set_capture_active(true);
    source(&mut mic).report = (1, MONO);
    mic.refresh(true).expect("hold");
    mic.set_capture_active(false);
    source(&mut mic).report = (1, STEREO);
    assert!(mic.refresh(false).expect("after lock"));
    assert_eq!(source(&mut mic).current, (2, STEREO));
    assert!(!gate.get());
}

/// [TC-RT-L0-083]
#[test]
fn input_format_failed_observation_or_reopen_closes_gate() {
    for probe in [true, false] {
        let (mut mic, gate) = setup();
        mic.set_capture_active(true);
        source(&mut mic).report = (1, MONO);
        source(&mut mic).fail_probe = probe;
        source(&mut mic).fail_open = !probe;
        assert!(matches!(mic.refresh(false), Err(RuntimeError::Audio(_))));
        assert!(!gate.get());
    }
}

/// [TC-RT-L0-084]
#[test]
fn input_format_delayed_attachment_loses_only_unsent_turns() {
    let mut preroll = RollingPreRollEngine::new(PreRollConfig::default_16k());
    preroll.begin_press(3);
    let chunks = preroll.push_samples(&[0.5; 1600]);
    assert!(!chunks.is_empty());
    let mut active = Some(TurnSession::<sonlo_ai::client::AiLiveClient>::new(
        3, None, None,
    ));
    let mut draining = VecDeque::from([
        TurnSession::<sonlo_ai::client::AiLiveClient>::new(1, None, None),
        TurnSession::<sonlo_ai::client::AiLiveClient>::new(2, None, None),
    ]);
    draining[1].pending_uplink = chunks.clone().into();
    active.as_mut().expect("active").pending_uplink = chunks.into();
    let mut cancelled = Vec::new();
    discard_input(&mut preroll, &mut active, &mut draining, |t| {
        cancelled.push(t.turn_gen);
    });
    assert!(active.is_none());
    assert_eq!(draining.len(), 1);
    assert_eq!(draining[0].turn_gen, 1);
    cancelled.sort_unstable();
    assert_eq!(cancelled, [2, 3]);
    assert!(preroll
        .finish_press(preroll.current_cap_seq())
        .trailing_chunks
        .is_empty());
}

fn ready_session() -> CoreStateMachine {
    let mut sm = CoreStateMachine::new();
    let pf = PreflightInput {
        mic_permission_granted: true,
        input_monitoring_ready: true,
        virtual_mic_ready: true,
        physical_mic_valid: true,
        physical_mic_count: 1,
        default_mic_loopback: false,
        hotkey_bound: true,
    };
    let now = Duration::ZERO;
    sm.start_session(
        pf.clone(),
        ModelConfigInput {
            has_api_key: true,
            target_language: Some("en".into()),
        },
        now,
    )
    .expect("start");
    sm.handle_event(
        CoreEvent::SetupComplete {
            conn_gen: sm.active_conn_gen().expect("connection"),
            lang_ver: 1,
            preflight_recheck: pf,
        },
        now,
    );
    sm
}

fn confirmed_press(sm: &mut CoreStateMachine) -> TurnSession {
    let now = Duration::ZERO;
    sm.on_ptt_down(now).expect("down");
    sm.handle_event(
        CoreEvent::SpeechConfirmed {
            press_id: sm.active_press_id().expect("press"),
        },
        now,
    );
    let mut turn =
        TurnSession::<sonlo_ai::client::AiLiveClient>::new(sm.active_turn_gen(), None, None);
    turn.pending_uplink.push_back(vec![100; 320]);
    turn
}

/// [TC-RT-L0-085]
#[test]
fn input_format_confirmed_release_returns_to_ready() {
    let mut sm = ready_session();
    let now = Duration::ZERO;
    confirmed_press(&mut sm);
    release_discarded(&mut sm, now);
    assert_eq!(sm.state(), TransportState::Ready);
    sm.on_ptt_down(now).expect("next press");
}

fn cancel_buffered(
    sm: &mut CoreStateMachine,
    active: &mut Option<TurnSession>,
    draining: &mut VecDeque<TurnSession>,
) -> (Vec<String>, Vec<SessionEvent>) {
    let mut transitions = Vec::new();
    let mut events = Vec::new();
    let mut preroll = RollingPreRollEngine::new(PreRollConfig::default_16k());
    discard_input(&mut preroll, active, draining, |turn| {
        discard_turn(
            sm,
            turn.turn_gen,
            Duration::ZERO,
            &mut transitions,
            &mut |event| events.push(event),
        );
    });
    (transitions, events)
}

fn late_standby(sm: &mut CoreStateMachine) {
    let actions = sm.handle_event(
        CoreEvent::StandbySetupComplete {
            conn_gen: sm.standby_conn_gen().expect("language standby"),
            lang_ver: sm.requested_lang_ver(),
        },
        Duration::ZERO,
    );
    assert!(!actions.iter().any(|action| matches!(
        action,
        CoreAction::FlushPendingTurnAndEnd { .. } | CoreAction::FlushPendingTurnAndContinue { .. }
    )));
    assert!(!sm.safety_gate().is_capture_open());
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
}

/// [TC-RT-L0-086]
#[test]
fn input_format_released_buffered_turn_publishes_idle_once() {
    for switching in [false, true] {
        let mut sm = ready_session();
        if switching {
            sm.set_target_language("fr", Duration::ZERO)
                .expect("switch");
        }
        let mut draining = VecDeque::from([confirmed_press(&mut sm)]);
        sm.on_ptt_up(Duration::ZERO);
        assert_eq!(sm.state(), TransportState::Tail);
        let (states, events) = cancel_buffered(&mut sm, &mut None, &mut draining);
        assert!(draining.is_empty());
        assert_eq!(sm.state(), TransportState::Ready);
        assert_eq!(states, [TransportState::Ready.canonical_label()]);
        assert!(matches!(
            events.as_slice(),
            [SessionEvent::SilentDiscard {
                state: TransportState::Ready
            }]
        ));
        assert!(sm.pending_turn().is_none());
        if switching {
            late_standby(&mut sm);
            assert_eq!(sm.active_lang_ver(), sm.requested_lang_ver());
        }
        assert_eq!(sm.state(), TransportState::Ready);
        assert!(!sm.safety_gate().is_capture_open());
        assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Silence);
    }
}

/// [TC-RT-L0-087]
#[test]
fn input_format_cancelled_language_turn_rejects_late_flush() {
    let mut sm = ready_session();
    sm.set_target_language("fr", Duration::ZERO)
        .expect("switch");
    let mut draining = VecDeque::from([confirmed_press(&mut sm)]);
    sm.on_ptt_up(Duration::ZERO);
    let (states, events) = cancel_buffered(&mut sm, &mut None, &mut draining);
    late_standby(&mut sm);
    assert_eq!(states, [TransportState::Ready.canonical_label()]);
    assert!(matches!(
        events.as_slice(),
        [SessionEvent::SilentDiscard {
            state: TransportState::Ready
        }]
    ));
    assert_eq!(sm.state(), TransportState::Ready);
}

/// [TC-RT-L0-088]
#[test]
fn input_format_older_playback_keeps_tail_until_rendered() {
    let mut sm = ready_session();
    let mut playing = confirmed_press(&mut sm);
    playing.pending_uplink.clear();
    let first = playing.turn_gen;
    sm.on_ptt_up(Duration::ZERO);
    let mut draining = VecDeque::from([playing, confirmed_press(&mut sm)]);
    sm.on_ptt_up(Duration::ZERO);
    let (states, events) = cancel_buffered(&mut sm, &mut None, &mut draining);
    assert!(states.is_empty() && events.is_empty());
    assert_eq!(sm.state(), TransportState::Tail);
    assert_eq!(sm.safety_gate().output_mode(), OutputGateMode::Translated);
    assert_eq!(draining.len(), 1);
    assert_eq!(draining[0].turn_gen, first);
    sm.handle_event(
        CoreEvent::TailRenderConfirmed { turn_gen: first },
        Duration::ZERO,
    );
    assert_eq!(sm.state(), TransportState::Ready);
}

/// [TC-RT-L0-089]
#[test]
fn input_format_stale_release_discards_without_reopening() {
    for switching in [false, true] {
        let (mut mic, gate) = setup();
        let mut sm = ready_session();
        if switching {
            sm.set_target_language("fr", Duration::ZERO)
                .expect("switch");
        }
        let mut active = Some(confirmed_press(&mut sm));
        mic.set_capture_active(true);
        source(&mut mic).report = (1, MONO);
        assert!(mic.refresh(true).expect("held"));
        let (states, events) = cancel_buffered(&mut sm, &mut active, &mut VecDeque::new());
        assert!(active.is_none() && states.is_empty() && events.is_empty());
        assert_eq!(sm.state(), TransportState::Translating);
        assert!(!gate.get());
        source(&mut mic).report = (0, MONO);
        assert!(mic.refresh(false).expect("discard deferred press"));
        release_discarded(&mut sm, Duration::ZERO);
        assert_eq!(sm.state(), TransportState::Ready);
        assert_eq!(source(&mut mic).current, (1, STEREO));
        assert!(!gate.get());
        if switching {
            late_standby(&mut sm);
        }
        source(&mut mic).report = (1, MONO);
        assert!(mic.refresh(false).expect("fresh observation"));
        assert!(!gate.get());
    }
}

/// [TC-RT-L0-090]
#[test]
fn input_format_held_language_change_blocks_standby_until_release() {
    let mut sm = ready_session();
    sm.set_target_language("fr", Duration::ZERO)
        .expect("switch");
    let mut active = Some(confirmed_press(&mut sm));
    cancel_buffered(&mut sm, &mut active, &mut VecDeque::new());
    late_standby(&mut sm);
    assert_eq!(sm.state(), TransportState::Translating);
    release_discarded(&mut sm, Duration::ZERO);
    assert_eq!(sm.state(), TransportState::Ready);
    sm.on_ptt_down(Duration::ZERO).expect("new press");
    assert!(sm.safety_gate().is_capture_open());
}

/// [TC-RT-L0-091]
#[test]
fn input_format_inconsistent_release_fails_muted() {
    let (mut mic, gate) = setup();
    mic.set_capture_active(true);
    source(&mut mic).report = (1, MONO);
    assert!(mic.refresh(true).expect("held"));
    source(&mut mic).fail_probe = true;
    assert!(matches!(mic.refresh(false), Err(RuntimeError::Audio(_))));
    assert!(!gate.get());
}
