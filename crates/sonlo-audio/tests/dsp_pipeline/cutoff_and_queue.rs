use std::time::Duration;

use sonlo_audio::cutoff::{DownlinkPipeline, OrderedTurnAudioQueue, TailEndCheck, TailState};
use sonlo_audio::virtual_mic::JitterPlaybackGate;

/// [TC-AUD-010] [TR3] [TR20]
#[test]
fn upstream_first_barge_in_discards_inflight_and_queued_old_chunks_and_resets_dsp() {
    let mut pipe = DownlinkPipeline::new(24_000, 48_000, 2048);

    let old_pcm: Vec<i16> = (0..4800).map(|_| 12_000_i16).collect();
    pipe.push_model_audio(1, &old_pcm);

    let mut out_first = vec![0.0_f32; 256];
    let read_n = pipe.consumer_read_frame(&mut out_first);
    assert!(read_n > 0);
    assert!(out_first.iter().any(|&s| s.abs() > 0.01));

    pipe.abort_turn_and_reset_dsp(1, 2);

    let late_old: Vec<i16> = (0..2400).map(|_| 20_000_i16).collect();
    assert!(!pipe.push_model_audio(1, &late_old));

    let mut out_after_abort = vec![99.0_f32; 512];
    let _ = pipe.consumer_read_frame(&mut out_after_abort);
    assert!(
        out_after_abort.iter().all(|&s| s == 0.0),
        "stale turn 1 in-flight/queued samples leaked after barge-in abort"
    );
    assert!(pipe.is_cutoff_confirmed(2));

    let new_pcm: Vec<i16> = (0..2400).map(|_| -8_000_i16).collect();
    assert!(pipe.push_model_audio(2, &new_pcm));
    let mut out_new = vec![0.0_f32; 512];
    pipe.consumer_read_frame(&mut out_new);
    assert!(
        out_new.iter().all(|&s| s <= 0.001),
        "new turn should not contain positive filter residue from aborted turn 1"
    );
}

/// [TC-AUD-010] [TR20]
#[test]
fn tail_render_confirmation_and_dual_timeout_guards() {
    let mut pipe = DownlinkPipeline::new(24_000, 48_000, 8192);
    let pcm: Vec<i16> = (0..2400).map(|_| 4_000_i16).collect();
    pipe.push_model_audio(1, &pcm);

    let t_release = Duration::from_secs(10);
    let mut tail = TailState::start(1, t_release, Duration::from_millis(10));

    let final_seq = pipe.mark_turn_complete_and_flush(1);
    tail.on_server_turn_complete(final_seq);

    assert_eq!(
        tail.check(
            t_release + Duration::from_secs(4),
            pipe.rendered_sample_seq(),
            pipe.has_pending_samples()
        ),
        TailEndCheck::Playing
    );

    let mut buf = vec![0.0_f32; 1024];
    while pipe.has_pending_samples() {
        pipe.consumer_read_frame(&mut buf);
    }

    let t_done = t_release + Duration::from_millis(220);
    assert_eq!(
        tail.check(
            t_done,
            pipe.rendered_sample_seq(),
            pipe.has_pending_samples()
        ),
        TailEndCheck::WaitingHardwareMargin
    );
    assert_eq!(
        tail.check(
            t_done + Duration::from_millis(12),
            pipe.rendered_sample_seq(),
            pipe.has_pending_samples()
        ),
        TailEndCheck::Completed
    );

    let mut empty_tail = TailState::start(2, Duration::from_secs(20), Duration::from_millis(10));
    assert_eq!(
        empty_tail.check(Duration::from_secs(22), 0, false),
        TailEndCheck::Playing
    );
    assert_eq!(
        empty_tail.check(
            Duration::from_secs(23) + Duration::from_millis(10),
            0,
            false
        ),
        TailEndCheck::IdleTimeoutComplete
    );

    let mut runaway_tail = TailState::start(3, Duration::from_secs(30), Duration::from_millis(10));
    runaway_tail.on_audio_chunk_received(Duration::from_secs(44));
    assert_eq!(
        runaway_tail.check(Duration::from_secs(45) + Duration::from_millis(1), 0, true),
        TailEndCheck::AbsoluteTimeoutProtocolError
    );
}

/// [TC-AUD-011] [F3-AC4] [TR20]
#[test]
fn ordered_turn_queue_preserves_fifo_supports_cancel_turn_and_out_of_order_completion() {
    let mut q = OrderedTurnAudioQueue::new();
    q.enqueue_turn(1);

    assert_eq!(q.push_audio(1, vec![100, 101]), vec![vec![100, 101]]);
    q.enqueue_turn(2);
    assert_eq!(q.head_turn_gen(), Some(1));

    assert!(q.push_audio(2, vec![200, 201]).is_empty());
    assert!(q.push_audio(2, vec![202, 203]).is_empty());
    assert_eq!(q.buffered_chunks_for(2), 2);

    assert_eq!(q.push_audio(1, vec![102, 103]), vec![vec![102, 103]]);
    let released = q.mark_turn_complete(1);
    assert_eq!(released, vec![(2, vec![vec![200, 201], vec![202, 203]])]);
    assert_eq!(q.head_turn_gen(), Some(2));
    assert_eq!(q.push_audio(2, vec![204, 205]), vec![vec![204, 205]]);
    assert!(q.mark_turn_complete(2).is_empty());
    assert!(q.is_empty());

    // cancel_turn on head unblocks buffered next turn immediately; cancel_turn on non-head leaves head untouched.
    q.enqueue_turn(10);
    q.enqueue_turn(11);
    q.enqueue_turn(12);
    assert!(q.push_audio(11, vec![110]).is_empty());
    assert!(q.push_audio(12, vec![120]).is_empty());
    assert!(q.cancel_turn(11).is_empty());
    assert_eq!(q.head_turn_gen(), Some(10));
    let unblocked = q.cancel_turn(10);
    assert_eq!(unblocked, vec![(12, vec![vec![120]])]);
    assert_eq!(q.head_turn_gen(), Some(12));

    q.clear_all();
    assert!(q.is_empty());

    // Out-of-order completion: Turn 6 finishes before Turn 5
    q.enqueue_turn(5);
    q.enqueue_turn(6);
    assert_eq!(q.push_audio(5, vec![500]), vec![vec![500]]);
    assert!(q.push_audio(6, vec![600, 601]).is_empty());
    assert!(q.mark_turn_complete(6).is_empty());
    assert_eq!(q.head_turn_gen(), Some(5));
    assert_eq!(q.mark_turn_complete(5), vec![(6, vec![vec![600, 601]])]);
    assert!(q.is_empty());
}

/// [TC-AUD-011] [TR20]
#[test]
fn jitter_playback_gate_absorbs_onset_jitter_and_flushes_short_draining_utterance() {
    let mut gate = JitterPlaybackGate::with_thresholds(5760, 3840);

    assert_eq!(gate.should_play(1920, false), (false, false));
    assert!(!gate.is_primed());

    assert_eq!(gate.should_play(5760, false), (true, false));
    assert!(gate.is_primed());
    assert_eq!(gate.should_play(128, false), (true, false));

    assert_eq!(gate.should_play(0, false), (false, true));
    assert!(!gate.is_primed());
    assert_eq!(gate.should_play(2000, false), (false, false));
    assert_eq!(gate.should_play(3840, false), (true, false));

    assert_eq!(gate.should_play(0, true), (false, false));
    assert_eq!(gate.should_play(1200, true), (true, false));
}

/// [TC-AUD-019] [TR20]
#[test]
fn ordered_turn_queue_ignores_late_chunks_and_caps_buffered_samples() {
    let mut q = OrderedTurnAudioQueue::with_max_buffered_samples_per_turn(10);

    // 1. Out-of-order completion on an unseen turn records it finished so late audio cannot deadlock queue
    assert!(q.mark_turn_complete(99).is_empty());
    assert!(q.push_audio(99, vec![1, 2, 3]).is_empty());
    assert!(q.is_empty());

    // Subsequent turn 100 is not blocked by late turn 99 chunk
    q.enqueue_turn(100);
    assert_eq!(q.push_audio(100, vec![42, 43]), vec![vec![42, 43]]);
    assert!(q.mark_turn_complete(100).is_empty());

    // 2. Late chunk for already-completed turn 100 or cancelled turn 101 is ignored
    assert!(q.push_audio(100, vec![99]).is_empty());
    q.enqueue_turn(101);
    assert!(q.cancel_turn(101).is_empty());
    assert!(q.push_audio(101, vec![88]).is_empty());
    assert!(q.is_empty());

    // 3. Per-turn sample cap prevents unbounded memory growth on waiting turns
    q.enqueue_turn(200);
    q.enqueue_turn(201);
    assert!(q.push_audio(201, vec![1; 6]).is_empty());
    assert!(q.push_audio(201, vec![2; 8]).is_empty()); // only 4 samples fit (cap = 10)
    assert!(q.push_audio(201, vec![3; 5]).is_empty()); // dropped (cap reached)
    let released = q.mark_turn_complete(200);
    assert_eq!(released.len(), 1);
    assert_eq!(released[0].0, 201);
    let total_samples: usize = released[0].1.iter().map(Vec::len).sum();
    assert_eq!(total_samples, 10);
}

/// [TC-AUD-020] [TR20]
#[test]
fn downlink_pipeline_split_overflow_idle_flush_and_invalid_rates() {
    // 1. Split producer/consumer across threads (verifies Send + lock-free SPSC)
    let pipe = DownlinkPipeline::new(24_000, 48_000, 64);
    let (mut prod, mut cons) = pipe.split();

    // Idle flush emits nothing
    assert_eq!(prod.mark_turn_complete_and_flush(1), 0);
    assert!(!cons.has_pending_samples());

    let consumer_handle = std::thread::spawn(move || {
        let mut total = 0usize;
        let mut buf = [0.0_f32; 256];
        for _ in 0..200 {
            let n = cons.consumer_read_frame(&mut buf);
            total += n;
            if cons.is_cutoff_confirmed(2) && !cons.has_pending_samples() && total > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        (total, cons.rendered_sample_seq())
    });

    let pcm: Vec<i16> = (0..1920).map(|_| 6_000_i16).collect();
    assert!(prod.push_model_audio(1, &pcm));
    let _final_seq = prod.mark_turn_complete_and_flush(1);
    std::thread::sleep(Duration::from_millis(15));
    prod.abort_turn_and_reset_dsp(1, 2);
    let (total_read, rendered_seq) = consumer_handle.join().expect("consumer thread joined");
    assert!(total_read > 0);
    assert!(rendered_seq > 0);

    // 2. Ring overflow: next_sample_seq advances ONLY for frames actually enqueued so TailState finishes
    let mut small = DownlinkPipeline::new(24_000, 48_000, 16);
    let huge: Vec<i16> = (0..24_000).map(|_| 2_000_i16).collect();
    assert!(small.push_model_audio(1, &huge));
    let final_seq = small.mark_turn_complete_and_flush(1);
    let mut drain_buf = [0.0_f32; 512];
    while small.has_pending_samples() {
        let _ = small.consumer_read_frame(&mut drain_buf);
    }
    assert_eq!(small.rendered_sample_seq(), final_seq);

    // 3. Invalid rates degrade safely without panic or OOM
    let mut zero_rate = DownlinkPipeline::new(0, 48_000, 16);
    assert!(!zero_rate.push_model_audio(1, &[100; 480]));
    assert_eq!(zero_rate.mark_turn_complete_and_flush(1), 0);

    let mut extreme = DownlinkPipeline::new(1, 100_000, 16);
    assert!(!extreme.push_model_audio(1, &[100; 480]));
    assert_eq!(extreme.mark_turn_complete_and_flush(1), 0);
}
