use super::*;
use sonlo_audio::cutoff::OrderedTurnAudioQueue;
use std::{sync::mpsc, time::Instant};

struct Offset(i16);
impl VoiceProcessor for Offset {
    fn process(&mut self, pcm: &[i16]) -> Result<Vec<i16>, VoiceError> {
        self.0 += 1;
        match pcm[0] {
            -1 => Err(VoiceError),
            -2 => panic!("processor panic"),
            -3 => Ok(vec![0; 24_001]),
            _ => Ok(pcm.iter().map(|v| v + self.0).collect()),
        }
    }
    fn finish(&mut self) -> Result<Vec<i16>, VoiceError> {
        Ok(vec![self.0])
    }
}

fn result(turn: &mut VoiceTurn) -> Result<(Vec<i16>, bool), VoiceError> {
    let start = Instant::now();
    loop {
        if let Some(output) = turn.poll(Instant::now())? {
            return Ok(output);
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "missing worker result"
        );
        std::thread::yield_now();
    }
}

/// [TC-RT-008] A full audio FIFO still accepts the tail and preserves turn-local state.
#[test]
fn voice_interleaved_turns_release_ordered_pcm_and_tail() {
    let stage = VoiceStage::new(|| Ok(Box::new(Offset(0))), VoiceLimits::default());
    let mut first = VoiceTurn::default();
    let mut next = VoiceTurn::default();
    let mut queue = OrderedTurnAudioQueue::new();
    queue.enqueue_turn(1);
    queue.enqueue_turn(2);
    first.submit(&stage, vec![10; 24_000]).expect("max input");
    next.submit(&stage, vec![30]).expect("next");
    for _ in 1..16 {
        first.submit(&stage, vec![10]).expect("capacity");
    }
    first.finish(&stage).expect("reserved finish");
    next.finish(&stage).expect("next tail");
    for last in [false, true] {
        let (pcm, done) = result(&mut next).expect("next result");
        assert_eq!(done, last);
        assert!(queue.push_audio(2, pcm).is_empty());
    }
    assert!(queue.mark_turn_complete(2).is_empty());
    for i in 1..=17 {
        let (pcm, done) = result(&mut first).expect("first result");
        assert_eq!(done, i == 17);
        let expected = match i {
            1 => vec![11; 24_000],
            17 => vec![16],
            _ => vec![10 + i],
        };
        assert_eq!(queue.push_audio(1, pcm), vec![expected]);
    }
    assert_eq!(
        queue.mark_turn_complete(1),
        vec![(2, vec![vec![31], vec![1]])]
    );
}

/// [TC-RT-009] Completed but uncollected output consumes capacity too.
#[test]
fn voice_overflow_rejects_block_and_pending_output() {
    let stage = VoiceStage::new(|| Ok(Box::new(Offset(0))), VoiceLimits::default());
    let mut turn = VoiceTurn::default();
    for _ in 0..16 {
        turn.submit(&stage, vec![4]).expect("within capacity");
    }
    assert!(turn.submit(&stage, vec![4]).is_err());
    assert!(turn.poll(Instant::now()).is_err());
    assert!(VoiceTurn::default()
        .submit(&stage, vec![0; 24_001])
        .is_err());
}

/// [TC-RT-010] Worker failures never deliver the original block.
#[test]
fn voice_faults_reject_pcm_and_close_turn() {
    for input in [-1, -2, -3, 0] {
        let stage = VoiceStage::new(
            move || {
                if input == 0 {
                    Err(VoiceError)
                } else {
                    Ok(Box::new(Offset(0)))
                }
            },
            VoiceLimits::default(),
        );
        let mut turn = VoiceTurn::default();
        turn.submit(&stage, vec![input]).expect("submitted");
        assert!(result(&mut turn).is_err());
        assert!(turn.submit(&stage, vec![8]).is_err());
    }
}

struct Block(mpsc::Sender<i16>, Arc<std::sync::Mutex<mpsc::Receiver<()>>>);
impl VoiceProcessor for Block {
    fn process(&mut self, pcm: &[i16]) -> Result<Vec<i16>, VoiceError> {
        self.0.send(pcm[0]).expect("observer");
        if pcm[0] == 1 {
            self.1
                .lock()
                .expect("lock")
                .recv_timeout(Duration::from_secs(3))
                .expect("release");
        }
        Ok(vec![77])
    }
    fn finish(&mut self) -> Result<Vec<i16>, VoiceError> {
        Ok(vec![])
    }
}

/// [TC-RT-011] A blocked call retains its slot through expiry and skips cancelled work.
#[test]
fn voice_timeout_discards_late_audio_and_recovers_after_exit() {
    let (tx, rx) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let wait = Arc::new(std::sync::Mutex::new(wait));
    let stage = VoiceStage::new(
        move || Ok(Box::new(Block(tx.clone(), wait.clone()))),
        VoiceLimits {
            workers: 1,
            ..VoiceLimits::default()
        },
    );
    let mut turn = VoiceTurn::default();
    turn.submit(&stage, vec![1]).expect("first");
    assert_eq!(rx.recv_timeout(Duration::from_secs(1)).expect("started"), 1);
    turn.submit(&stage, vec![2]).expect("queued");
    assert!(turn
        .poll(Instant::now() + Duration::from_millis(251))
        .is_err());
    assert!(VoiceTurn::default().submit(&stage, vec![3]).is_err());
    release.send(()).expect("release");
    let start = Instant::now();
    let mut fresh = VoiceTurn::default();
    while fresh.submit(&stage, vec![4]).is_err() {
        assert!(start.elapsed() < Duration::from_secs(2));
        fresh = VoiceTurn::default();
        std::thread::yield_now();
    }
    assert_eq!(result(&mut fresh).expect("recovered"), (vec![77], false));
    assert_eq!(rx.try_recv().expect("only fresh"), 4);
    assert!(turn.poll(Instant::now()).is_err());
}

/// [TC-RT-012] The deadline starts when queued, including time behind an earlier block.
#[test]
fn voice_queued_block_expires_without_new_budget() {
    let stage = VoiceStage::new(|| Ok(Box::new(Offset(0))), VoiceLimits::default());
    let mut turn = VoiceTurn::default();
    turn.submit(&stage, vec![3]).expect("first");
    turn.submit(&stage, vec![4]).expect("second");
    let expired = Instant::now() + Duration::from_millis(251);
    assert_eq!(result(&mut turn).expect("first"), (vec![4], false));
    assert!(turn.poll(expired).is_err());
}

/// [TC-RT-020] Poll stays nonblocking while conversion is within its deadline.
#[test]
fn voice_delayed_processor_returns_only_after_release() {
    let (tx, rx) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let wait = Arc::new(std::sync::Mutex::new(wait));
    let stage = VoiceStage::new(
        move || Ok(Box::new(Block(tx.clone(), wait.clone()))),
        VoiceLimits::default(),
    );
    let mut turn = VoiceTurn::default();
    let start = Instant::now();
    turn.submit(&stage, vec![1]).expect("submit");
    assert_eq!(rx.recv_timeout(Duration::from_secs(1)).expect("started"), 1);
    for ms in [50, 100, 150] {
        assert_eq!(
            turn.poll(start + Duration::from_millis(ms))
                .expect("pending"),
            None
        );
    }
    release.send(()).expect("release");
    let within_budget = start + Duration::from_millis(200);
    loop {
        if let Some(output) = turn.poll(within_budget).expect("within budget") {
            assert_eq!(output, (vec![77], false));
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(2));
        std::thread::yield_now();
    }
}

use crate::xvc::{FrameKind as K, PreparationError, Warmup};

fn advance(s: &mut TurnScheduler, now: Instant, ms: u64) -> usize {
    let mut request = s.next_action(now).expect("work");
    if request.kind == K::BeginTurn {
        s.reply(&request.reply(K::Ready), now).expect("begin");
        request = s.next_action(now).expect("pcm");
    }
    let count = request.real_samples as usize;
    let done = now + Duration::from_millis(ms);
    if count != 0 {
        let mut audio = request.reply(K::Audio);
        audio.payload.clone_from(&request.payload);
        audio.real_samples = request.real_samples;
        s.reply(&audio, done).expect("audio");
    }
    s.reply(
        &request.reply(if request.kind == K::Drain {
            K::Drained
        } else {
            K::StepDone
        }),
        done,
    )
    .expect("ack");
    count
}

/// [TC-RT-101] In-flight samples still count against the per-turn budget.
#[test]
fn scheduler_cap_includes_dispatched_samples() {
    let now = Instant::now();
    let mut s = TurnScheduler::new(StepTier::default());
    s.submit(1, vec![1; 84000], now).expect("3500ms");
    let begin = s.next_action(now).expect("begin");
    s.reply(&begin.reply(K::Ready), now).expect("ready");
    let step = s.next_action(now).expect("step");
    assert_eq!((step.flags, step.real_samples), (1, 5760));
    assert_eq!(
        s.submit(1, vec![1; 240], now),
        Err(TurnFault::BufferCapExceeded)
    );
    s.submit(2, vec![1; 5760], now).expect("neighbor");
    let cancel = s.next_action(now).expect("cancel");
    assert_eq!(cancel.kind, K::CancelTurn);
    s.reply(&step.reply(K::StepDone), now).expect("stale");
    s.reply(&cancel.reply(K::Cancelled), now)
        .expect("cancelled");
    assert_eq!(s.next_action(now).expect("neighbor").turn_gen, 2);
}

/// [TC-RT-102] Exact watchdog, backlog and consecutive slow-step thresholds.
#[test]
fn scheduler_latency_boundaries_isolate_faults() {
    let now = Instant::now();
    for ms in [699, 700] {
        let mut s = TurnScheduler::new(StepTier::default());
        s.submit(1, vec![0; 5760], now).expect("submit");
        advance(&mut s, now, ms);
        assert_eq!(
            s.events.iter().any(|ev| matches!(
                ev,
                VoiceStageEvent::TurnFaulted(1, TurnFault::StepWatchdogTimeout)
            )),
            ms == 700
        );
    }
    for (remaining, last, fault) in [
        (60000, 170, false),
        (60240, 170, true),
        (60240, 160, false),
        (60240, 150, false),
    ] {
        let mut s = TurnScheduler::new(StepTier::default());
        s.submit(1, vec![0; remaining + 5760 + 7680], now)
            .expect("submit");
        for (i, ms) in [170, 170, last].into_iter().enumerate() {
            advance(&mut s, now + Duration::from_secs(i as u64), ms);
            assert_eq!(
                s.events.iter().any(|ev| matches!(
                    ev,
                    VoiceStageEvent::TurnFaulted(1, TurnFault::SustainedOverload)
                )),
                fault && i == 2
            );
        }
    }
}

/// [TC-RT-103] Both tiers preserve short turns including the interval between a step and first window.
#[test]
fn scheduler_short_turns_drain_exactly() {
    for tier in [StepTier::LowLatency160, StepTier::Steady200] {
        for n in [0, 1, 3839, 3840, 4320, 4800, 5759, 5760] {
            let mut s = TurnScheduler::new(tier);
            let now = Instant::now();
            s.submit(1, vec![1; n], now).expect("input");
            s.finish(1);
            if n > 0 {
                assert_eq!(advance(&mut s, now, 1), n);
            }
            if n == 5760 {
                assert_eq!(advance(&mut s, now + Duration::from_millis(2), 1), 0);
            }
            assert!(matches!(s.events.back(), Some(VoiceStageEvent::Drained(1))));
            assert!(s.next_action(now).is_none());
        }
    }
}

/// [TC-RT-104] Replay packet times and service times without sleeping.
#[test]
fn scheduler_burst_traces_preserve_samples() {
    let traces: Vec<serde_json::Value> = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/personal-voice/bursts.json"
    ))
    .expect("fixtures");
    assert_eq!(traces.len(), 9);
    for trace in traces {
        for tier in [StepTier::LowLatency160, StepTier::Steady200] {
            let mut s = TurnScheduler::new(tier);
            let delay = trace["step_delay_ms"].as_u64().expect("delay");
            let start = Instant::now();
            let mut next = 0;
            let mut expected = Vec::new();
            for turn in trace["turns"].as_array().expect("turns") {
                let id = turn["turn_gen"].as_u64().expect("id");
                for packet in turn["packets"].as_array().expect("packets") {
                    let at = packet["at_ms"].as_u64().expect("time");
                    while next + delay <= at && s.has_work() {
                        advance(&mut s, start + Duration::from_millis(next), delay);
                        next += delay;
                    }
                    next = next.max(at);
                    s.submit(
                        id,
                        vec![1; packet["samples"].as_u64().expect("samples") as usize],
                        start + Duration::from_millis(at),
                    )
                    .expect("burst");
                }
                s.finish(id);
                expected.push((id, turn["input_samples"].as_u64().expect("size")));
            }
            if tier == StepTier::LowLatency160 && trace["name"] == "gpu_contention" {
                for i in 0..3 {
                    advance(&mut s, start + Duration::from_millis(i * delay), delay);
                }
                assert!(matches!(
                    s.events.back(),
                    Some(VoiceStageEvent::TurnFaulted(
                        1,
                        TurnFault::SustainedOverload
                    ))
                ));
                assert_eq!(
                    s.next_action(start + Duration::from_millis(3 * delay))
                        .expect("cancel")
                        .kind,
                    K::CancelTurn
                );
                continue;
            }
            for _ in 0..100 {
                if !s.has_work() {
                    break;
                }
                advance(&mut s, start + Duration::from_millis(next), delay);
                next += delay;
            }
            for (id, n) in expected {
                assert!(s
                    .events
                    .iter()
                    .any(|e| matches!(e,VoiceStageEvent::Drained(t) if *t==id)));
                assert_eq!(
                    s.events
                        .iter()
                        .map(|e| match e {
                            VoiceStageEvent::Audio(t, p) if *t == id => p.len() as u64,
                            _ => 0,
                        })
                        .sum::<u64>(),
                    n
                );
            }
        }
    }
}
/// [TC-RT-105] A slow warmup resets the streak and the total deadline is exclusive.
#[test]
fn warmup_deadline_requires_consecutive_fast_steps() {
    for total in [29900, 30000] {
        let mut w = Warmup::new(StepTier::default());
        for ms in [159, 159, 160, 159, 159] {
            assert!(!w
                .observe(Duration::from_millis(ms), Duration::from_secs(1))
                .expect("time"));
        }
        let result = w.observe(Duration::from_millis(159), Duration::from_millis(total));
        if total == 30000 {
            assert!(matches!(result, Err(PreparationError::Timeout)));
        } else {
            assert!(result.expect("ready"));
        }
    }
}

/// [TC-RT-115] Late input cannot recreate a completed or cancelled turn.
#[test]
fn scheduler_terminal_turns_reject_late_input() {
    let now = Instant::now();
    let mut s = TurnScheduler::new(StepTier::default());
    s.submit(1, vec![0; 5760], now).expect("first");
    s.submit(2, vec![0; 1], now).expect("second");
    s.cancel_turn(1, now);
    assert_eq!(s.submit(1, vec![1], now), Err(TurnFault::Closed));
    s.finish(1);
    s.finish(2);
    assert_eq!(advance(&mut s, now, 1), 1);
    assert_eq!(s.submit(2, vec![2], now), Err(TurnFault::Closed));
    assert!(matches!(s.events.pop_front(),Some(VoiceStageEvent::Audio(2,pcm)) if pcm==[0]));
    assert_eq!(s.events.len(), 1);
    assert!(matches!(
        s.events.front(),
        Some(VoiceStageEvent::Drained(2))
    ));
}

/// [TC-RT-116] Slow streak starts again after an exact tier step.
#[test]
fn scheduler_equal_duration_resets_slow_streak() {
    let mut s = TurnScheduler::new(StepTier::default());
    let start = Instant::now();
    s.submit(1, vec![1; 84000], start).expect("submit");
    for (i, ms) in [170, 170, 160, 170, 170, 170].into_iter().enumerate() {
        let now = start + Duration::from_secs(i as u64);
        let n = advance(&mut s, now, ms);
        if i < 5 {
            s.submit(1, vec![1; n], now + Duration::from_millis(ms))
                .expect("healthy");
        }
        assert_eq!(
            matches!(
                s.events.back(),
                Some(VoiceStageEvent::TurnFaulted(
                    1,
                    TurnFault::SustainedOverload
                ))
            ),
            i == 5
        );
    }
}
