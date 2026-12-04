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
