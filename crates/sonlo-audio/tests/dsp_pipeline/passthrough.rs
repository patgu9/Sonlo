use sonlo_audio::passthrough::{ClockDriftController, PassthroughBuffer};

/// [TC-AUD-012] [TR10] [P0-6]
#[test]
fn passthrough_anti_reread_prebuffer_cap_underrun_fade_pi_clamp_and_exit_drain() {
    let mut pt = PassthroughBuffer::new(48_000, 60, 400);

    // Pre-buffer > 60 ms evicts oldest block automatically
    let block0 = vec![0.2_f32; 48 * 25];
    let block1 = vec![0.5_f32; 48 * 25];
    let block2 = vec![0.8_f32; 48 * 25];
    pt.push_prebuffer(900, &block0);
    pt.push_prebuffer(1000, &block1);
    pt.push_prebuffer(1025, &block2);

    // Anti-reread forwards only blocks >= watermark (1025 ms)
    let forwarded = pt.drain_prebuffer_after(1025);
    assert_eq!(forwarded.len(), block2.len());
    assert!((forwarded[0] - 0.8).abs() < 1e-6);

    // Consumer underrun applies <= 3 ms linear fade-out and pads tail with 0.0
    pt.push_live(&vec![1.0_f32; 200]); // 200 samples < 512 requested
    let mut out = vec![9.0_f32; 512];
    let read_n = pt.consumer_read_live(&mut out);
    assert_eq!(read_n, 200);
    // Fade-out spans last 144 samples (3 ms @ 48 kHz) of the 200 samples -> monotonically decreases
    assert!(out[55] > 0.99);
    assert!(out[199] < 0.05);
    assert!(out[200..].iter().all(|&s| s == 0.0));

    // Overflow consumer_drop_oldest reduces ring occupancy cleanly
    pt.push_live(&vec![0.7_f32; 1000]);
    assert_eq!(pt.consumer_drop_oldest(400), 400);
    assert_eq!(pt.live_len(), 600);

    // Exit drain leaves zero stale samples
    pt.drain_on_exit();
    assert_eq!(pt.live_len(), 0);

    // PI clock-drift controller clamps strictly within ±0.5% and resets cleanly
    let mut pi = ClockDriftController::new(50.0);
    for _ in 0..1000 {
        let ratio = pi.update(350.0);
        assert!(
            (0.995..=1.005).contains(&ratio),
            "ratio out of ±0.5% clamp: {ratio}"
        );
    }
    for _ in 0..1000 {
        let ratio = pi.update(0.0);
        assert!(
            (0.995..=1.005).contains(&ratio),
            "ratio out of ±0.5% clamp: {ratio}"
        );
    }
    pi.reset();
    let neutral = pi.update(50.0);
    assert!((neutral - 1.0).abs() < 1e-9);
}

/// [TC-AUD-023] [TR10] [P0-6]
#[test]
fn passthrough_split_straddling_block_slicing_and_hard_prebuffer_cap() {
    let pt = PassthroughBuffer::new(48_000, 60, 400);
    let (mut prod, mut cons) = pt.split();

    // 1. Straddling block slicing: 25 ms block starting at 1000 ms (1200 samples @ 48 kHz)
    // First 10 ms (480 samples) = 0.25, remaining 15 ms (720 samples) = 0.75
    let mut straddling = vec![0.25_f32; 480];
    straddling.extend(vec![0.75_f32; 720]);
    prod.push_prebuffer(1000, &straddling);

    let sliced = prod.drain_prebuffer_after(1010);
    assert_eq!(sliced.len(), 720);
    assert!(sliced.iter().all(|&s| (s - 0.75).abs() < 1e-6));

    // 2. Hard sample-count cap bounds prebuffer even under constant timestamps
    let max_cap = (48_000 * 60) / 1000; // 2880 samples
    let block = vec![0.5_f32; 960];
    for _ in 0..50 {
        prod.push_prebuffer(1000, &block);
        assert!(
            prod.prebuffer_samples() <= max_cap,
            "prebuffer_samples {} exceeded hard cap {}",
            prod.prebuffer_samples(),
            max_cap
        );
    }

    // 3. Split producer/consumer live SPSC + request_exit_drain across threads
    prod.push_live(&vec![0.4_f32; 512]);
    let mut frame = vec![0.0_f32; 256];
    assert_eq!(cons.consumer_read_live(&mut frame), 256);
    assert!((frame[0] - 0.4).abs() < 1e-6);

    prod.request_exit_drain();
    let mut after_drain = vec![1.0_f32; 256];
    assert_eq!(cons.consumer_read_live(&mut after_drain), 0);
    assert!(after_drain.iter().all(|&s| s == 0.0));
}
