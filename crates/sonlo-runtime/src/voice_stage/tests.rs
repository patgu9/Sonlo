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
