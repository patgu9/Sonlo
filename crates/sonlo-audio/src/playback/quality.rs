use std::sync::atomic::{AtomicUsize, Ordering};

use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::HeapRb;

use super::{fade_samples_for_rate, pcm16_to_f32, CallbackUnderrunPuller};
use crate::resampler::StreamingMonoResampler;

const SRC_RATE: u32 = 24_000;
const DST_RATE: u32 = 48_000;
const CALLBACK_FRAMES: usize = 480; // 10 ms at 48 kHz
const SINE_HZ: f64 = 200.0;
const SINE_PEAK: f64 = 24_000.0;
const NEAR_ZERO_EPS: f32 = 1e-4;
const ACTIVE_EPS: f32 = 1e-3;

struct PullerHarness {
    puller: CallbackUnderrunPuller,
}

impl PullerHarness {
    fn new(sample_rate: u32) -> Self {
        Self {
            puller: CallbackUnderrunPuller::new(sample_rate),
        }
    }

    fn reset(&mut self) {
        self.puller.reset();
    }

    fn is_primed(&self) -> bool {
        self.puller.is_primed()
    }

    fn render_callback(
        &mut self,
        cons: &mut ringbuf::HeapCons<f32>,
        draining: bool,
        total_frames: usize,
        underruns: &AtomicUsize,
        out: &mut Vec<f32>,
    ) {
        self.puller
            .begin(cons.occupied_len(), draining, total_frames, underruns);
        for _ in 0..total_frames {
            let s = self.puller.next_sample(cons, underruns);
            out.push(s);
        }
    }
}

struct ScheduledPacket {
    at_ms: usize,
    duration_ms: usize,
}

struct ScenarioReport {
    output: Vec<f32>,
    pushed_samples: usize,
    pushed_energy: f64,
    remaining_in_ring: usize,
    underruns: usize,
    first_active: usize,
    last_active: usize,
    active_duration_frames: usize,
    duration_excess_frames: usize,
    max_internal_near_zero_frames: usize,
    internal_multi_frame_gaps: usize,
    max_adjacent_step: f32,
    max_adjacent_step_idx: usize,
    rendered_energy: f64,
}

fn generate_pcm24k_sine(start_sample: usize, count: usize) -> Vec<i16> {
    (0..count)
        .map(|i| {
            let phase = 2.0 * std::f64::consts::PI * SINE_HZ * ((start_sample + i) as f64)
                / f64::from(SRC_RATE);
            (phase.sin() * SINE_PEAK).round() as i16
        })
        .collect()
}

fn run_scheduled_scenario(label: &str, schedule: &[ScheduledPacket]) -> ScenarioReport {
    let tuples: Vec<(usize, usize)> = schedule.iter().map(|p| (p.at_ms, p.duration_ms)).collect();
    run_scheduled_scenario_with(label, DST_RATE, CALLBACK_FRAMES, &tuples)
}

fn run_scheduled_scenario_with(
    label: &str,
    dst_rate: u32,
    callback_frames: usize,
    schedule: &[(usize, usize)],
) -> ScenarioReport {
    let rb = HeapRb::<f32>::new((dst_rate as usize) * 8);
    let (mut prod, mut cons) = rb.split();
    let mut resampler = StreamingMonoResampler::new(SRC_RATE, dst_rate);
    let mut harness = PullerHarness::new(dst_rate);
    let underruns = AtomicUsize::new(0);

    let mut src_cursor = 0usize;
    let mut pushed_samples = 0usize;
    let mut pushed_energy = 0.0_f64;
    let mut draining = false;
    let mut next_pkt_idx = 0usize;
    let mut output = Vec::new();

    let last_pkt_ms = schedule.last().map_or(0, |&(at_ms, _)| at_ms);
    let mut quiet_callbacks_after_drain = 0usize;

    loop {
        let output_frame = output.len();
        while next_pkt_idx < schedule.len()
            && (schedule[next_pkt_idx].0 as u64) * u64::from(dst_rate)
                <= 1000 * (output_frame as u64)
        {
            let (_, duration_ms) = schedule[next_pkt_idx];
            let count = (SRC_RATE as usize * duration_ms) / 1000;
            let pcm = generate_pcm24k_sine(src_cursor, count);
            src_cursor += count;
            let f32_in = pcm16_to_f32(&pcm);
            let upsampled = resampler.push(&f32_in);
            for s in upsampled {
                pushed_energy += f64::from(s) * f64::from(s);
                pushed_samples += 1;
                assert!(prod.try_push(s).is_ok(), "ring buffer overflow in test");
            }
            next_pkt_idx += 1;
            if next_pkt_idx == schedule.len() {
                let flushed = resampler.flush();
                for s in flushed {
                    pushed_energy += f64::from(s) * f64::from(s);
                    pushed_samples += 1;
                    assert!(prod.try_push(s).is_ok(), "ring buffer overflow on flush");
                }
                draining = true;
            }
        }

        let before_len = output.len();
        harness.render_callback(
            &mut cons,
            draining,
            callback_frames,
            &underruns,
            &mut output,
        );
        let cb_peak = output[before_len..]
            .iter()
            .map(|s| s.abs())
            .fold(0.0_f32, f32::max);

        if draining && cons.occupied_len() == 0 && cb_peak < NEAR_ZERO_EPS {
            quiet_callbacks_after_drain += 1;
            if quiet_callbacks_after_drain >= 4 {
                break;
            }
        } else {
            quiet_callbacks_after_drain = 0;
        }

        assert!(
            (output_frame as u64) * 1000 <= (last_pkt_ms as u64 + 2000) * u64::from(dst_rate),
            "{label}: scenario failed to drain within 2s after last packet"
        );
    }

    let report = analyze_output(
        output,
        pushed_samples,
        pushed_energy,
        cons.occupied_len(),
        underruns.load(Ordering::Relaxed),
    );
    println!(
        "[{label}] pushed={pushed_samples} active={first_active}..={last_active} (span={} excess={}) max_near_zero={} ({:.2}ms) gaps={} max_step={:.6}@{} underruns={} energy_ratio={:.4}",
        report.active_duration_frames,
        report.duration_excess_frames,
        report.max_internal_near_zero_frames,
        report.max_internal_near_zero_frames as f64 * 1000.0 / f64::from(dst_rate),
        report.internal_multi_frame_gaps,
        report.max_adjacent_step,
        report.max_adjacent_step_idx,
        report.underruns,
        report.rendered_energy / report.pushed_energy.max(1e-9),
        first_active = report.first_active,
        last_active = report.last_active,
    );
    report
}

fn analyze_output(
    output: Vec<f32>,
    pushed_samples: usize,
    pushed_energy: f64,
    remaining_in_ring: usize,
    underruns: usize,
) -> ScenarioReport {
    let first_active = output
        .iter()
        .position(|s| s.abs() > ACTIVE_EPS)
        .unwrap_or(0);
    let last_active = output
        .iter()
        .rposition(|s| s.abs() > ACTIVE_EPS)
        .unwrap_or(0);
    let active_duration_frames = if last_active >= first_active && !output.is_empty() {
        last_active - first_active + 1
    } else {
        0
    };
    let duration_excess_frames = active_duration_frames.saturating_sub(pushed_samples);

    let mut max_internal_near_zero_frames = 0usize;
    let mut internal_multi_frame_gaps = 0usize;
    let mut cur_run = 0usize;
    if last_active > first_active {
        for &s in &output[first_active..=last_active] {
            if s.abs() < NEAR_ZERO_EPS {
                cur_run += 1;
                if cur_run > max_internal_near_zero_frames {
                    max_internal_near_zero_frames = cur_run;
                }
            } else {
                if cur_run >= 2 {
                    internal_multi_frame_gaps += 1;
                }
                cur_run = 0;
            }
        }
    }

    let mut max_adjacent_step = 0.0_f32;
    let mut max_adjacent_step_idx = 0usize;
    for (idx, w) in output.windows(2).enumerate() {
        let step = (w[1] - w[0]).abs();
        if step > max_adjacent_step {
            max_adjacent_step = step;
            max_adjacent_step_idx = idx + 1;
        }
    }

    let rendered_energy: f64 = output.iter().map(|&s| f64::from(s) * f64::from(s)).sum();

    ScenarioReport {
        output,
        pushed_samples,
        pushed_energy,
        remaining_in_ring,
        underruns,
        first_active,
        last_active,
        active_duration_frames,
        duration_excess_frames,
        max_internal_near_zero_frames,
        internal_multi_frame_gaps,
        max_adjacent_step,
        max_adjacent_step_idx,
        rendered_energy,
    }
}

fn max_step(samples: &[f32]) -> f32 {
    samples
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max)
}

/// [TC-AUD-049] [Playback Quality: Paced 20ms Chunks]
#[test]
fn paced_20ms_chunks_avoid_rebuffer_dropout_clicks_and_audio_loss() {
    let mut schedule = vec![ScheduledPacket {
        at_ms: 0,
        duration_ms: 160,
    }];
    for step in 0..10 {
        schedule.push(ScheduledPacket {
            at_ms: 160 + step * 20,
            duration_ms: 20,
        });
    }

    let report = run_scheduled_scenario("paced_20ms", &schedule);
    let fade_budget = fade_samples_for_rate(DST_RATE); // 144 frames = 3 ms

    assert_eq!(report.remaining_in_ring, 0, "all pushed samples must drain");
    assert!(
        report.underruns <= 1,
        "tiny sinc-delay shortage should be counted at most once, got {}",
        report.underruns
    );
    assert!(
        report.max_internal_near_zero_frames < fade_budget,
        "internal near-zero silence must stay < 3 ms ({fade_budget} frames), got {} frames ({:.2} ms)",
        report.max_internal_near_zero_frames,
        report.max_internal_near_zero_frames as f64 * 1000.0 / f64::from(DST_RATE)
    );
    assert!(
        report.duration_excess_frames <= CALLBACK_FRAMES,
        "active duration excess must be <= 1 callback ({CALLBACK_FRAMES} frames), got {} frames",
        report.duration_excess_frames
    );
    assert!(
        report.max_adjacent_step < 0.05,
        "peak adjacent step (incl. fade & resume) must be < 0.05, got {:.6} at frame {}",
        report.max_adjacent_step,
        report.max_adjacent_step_idx
    );
    assert!(
        report.active_duration_frames + fade_budget >= report.pushed_samples,
        "audio must not be swallowed: active={} vs pushed={}",
        report.active_duration_frames,
        report.pushed_samples
    );
    let energy_ratio = report.rendered_energy / report.pushed_energy.max(1e-9);
    assert!(
        energy_ratio >= 0.95,
        "rendered energy ratio must show no swallowed audio (>= 0.95), got {energy_ratio:.4}"
    );
}

/// [TC-AUD-050] [Playback Quality: Regular 100ms Chunks]
#[test]
fn regular_100ms_chunks_stream_uninterrupted_with_zero_gaps_and_unchanged_step() {
    let mut schedule = vec![ScheduledPacket {
        at_ms: 0,
        duration_ms: 160,
    }];
    for step in 0..6 {
        schedule.push(ScheduledPacket {
            at_ms: 100 + step * 100,
            duration_ms: 100,
        });
    }

    let report = run_scheduled_scenario("regular_100ms", &schedule);

    // Build reference uninterrupted resampled output to verify zero added latency or fade.
    let mut ref_rs = StreamingMonoResampler::new(SRC_RATE, DST_RATE);
    let mut expected = Vec::new();
    let mut src_cursor = 0usize;
    for pkt in &schedule {
        let count = (SRC_RATE as usize * pkt.duration_ms) / 1000;
        let pcm = generate_pcm24k_sine(src_cursor, count);
        src_cursor += count;
        expected.extend(ref_rs.push(&pcm16_to_f32(&pcm)));
    }
    expected.extend(ref_rs.flush());

    assert_eq!(report.remaining_in_ring, 0);
    assert_eq!(report.underruns, 0, "regular stream must have 0 underruns");
    assert_eq!(
        report.internal_multi_frame_gaps, 0,
        "regular stream must have 0 internal gaps"
    );
    assert!(
        report.max_adjacent_step < 0.05,
        "regular stream max step must stay < 0.05, got {:.6}",
        report.max_adjacent_step
    );
    assert!(
        report.output.len() >= expected.len(),
        "output shorter than expected signal"
    );
    assert_eq!(
        &report.output[..expected.len()],
        expected.as_slice(),
        "uninterrupted regular signal must pass through with zero added latency or fade"
    );
}

/// [TC-AUD-051] [Playback Quality: Longer Stall]
#[test]
fn longer_stall_gates_at_80ms_counts_once_and_resumes_without_click() {
    let schedule = vec![
        ScheduledPacket {
            at_ms: 0,
            duration_ms: 160,
        },
        ScheduledPacket {
            at_ms: 180,
            duration_ms: 120,
        },
        ScheduledPacket {
            at_ms: 280,
            duration_ms: 100,
        },
        ScheduledPacket {
            at_ms: 380,
            duration_ms: 100,
        },
        ScheduledPacket {
            at_ms: 480,
            duration_ms: 100,
        },
        ScheduledPacket {
            at_ms: 580,
            duration_ms: 100,
        },
        ScheduledPacket {
            at_ms: 680,
            duration_ms: 100,
        },
    ];

    let report = run_scheduled_scenario("longer_stall", &schedule);

    assert_eq!(report.remaining_in_ring, 0, "all pushed samples must drain");
    assert_eq!(
        report.underruns, 1,
        "longer stall must count underrun exactly once"
    );
    assert!(
        report.max_internal_near_zero_frames >= CALLBACK_FRAMES,
        "longer stall must still emit silence while stalled, got {} frames",
        report.max_internal_near_zero_frames
    );
    assert!(
        report.max_adjacent_step < 0.05,
        "longer stall fade-out and resume must have no jump > 0.05, got {:.6} at frame {}",
        report.max_adjacent_step,
        report.max_adjacent_step_idx
    );
    let energy_ratio = report.rendered_energy / report.pushed_energy.max(1e-9);
    assert!(
        energy_ratio >= 0.95,
        "longer stall must not swallow audio (energy ratio >= 0.95), got {energy_ratio:.4}"
    );
}

/// [TC-AUD-052] [Playback Quality: Single-Frame Shortage & Drain Fade]
#[test]
fn single_frame_shortage_and_drain_fade_continuously_across_callbacks() {
    // Part A: Single-frame mid-callback underrun (!draining) must fade smoothly across callbacks.
    let rb = HeapRb::<f32>::new(16_384);
    let (mut prod, mut cons) = rb.split();
    let mut harness = PullerHarness::new(DST_RATE);
    let underruns = AtomicUsize::new(0);
    let mut out = Vec::new();

    // Prime past 120 ms (5760) with exact amount so callback 12 has (CALLBACK_FRAMES - 1) samples.
    let initial_samples = CALLBACK_FRAMES * 13 - 1; // 6239 samples -> 479 left on cb 12
    for _ in 0..initial_samples {
        assert!(prod.try_push(0.8).is_ok());
    }
    for _ in 0..13 {
        harness.render_callback(&mut cons, false, CALLBACK_FRAMES, &underruns, &mut out);
    }
    assert_eq!(underruns.load(Ordering::Relaxed), 1);
    assert!(!harness.is_primed(), "gate must be unprimed after underrun");

    // Next callback is empty: fade must continue smoothly from callback 12 into callback 13.
    harness.render_callback(&mut cons, false, CALLBACK_FRAMES, &underruns, &mut out);
    assert_eq!(
        underruns.load(Ordering::Relaxed),
        1,
        "empty callback during rebuffer must not double-count underrun"
    );
    assert_eq!(
        *out.last().expect("non-empty output"),
        0.0,
        "fade must reach silence within the next callback"
    );

    // Resume after 80 ms rebuffer (3840 samples) must ramp smoothly back to 0.8.
    for _ in 0..3_840 {
        assert!(prod.try_push(0.8).is_ok());
    }
    harness.render_callback(&mut cons, false, CALLBACK_FRAMES, &underruns, &mut out);

    // Check continuity starting right after initial DC onset (frame 1..).
    let peak_step_underrun = max_step(&out[1..]);
    println!("[single_frame_underrun] peak_step={peak_step_underrun:.6}");
    assert!(
        peak_step_underrun < 0.05,
        "single-frame underrun fade + resume must have no jump > 0.05, got {peak_step_underrun:.6}"
    );

    // Part B: Single-frame mid-callback drain (draining=true) must also fade across callbacks with 0 underruns.
    let rb_d = HeapRb::<f32>::new(8_192);
    let (mut prod_d, mut cons_d) = rb_d.split();
    let mut harness_d = PullerHarness::new(DST_RATE);
    let underruns_d = AtomicUsize::new(0);
    let mut out_d = Vec::new();

    for _ in 0..(CALLBACK_FRAMES - 1) {
        assert!(prod_d.try_push(0.8).is_ok());
    }
    harness_d.render_callback(&mut cons_d, true, CALLBACK_FRAMES, &underruns_d, &mut out_d);
    harness_d.render_callback(&mut cons_d, true, CALLBACK_FRAMES, &underruns_d, &mut out_d);
    assert_eq!(underruns_d.load(Ordering::Relaxed), 0);
    assert_eq!(*out_d.last().expect("non-empty drain output"), 0.0);
    let peak_step_drain = max_step(&out_d[1..]);
    println!("[single_frame_drain] peak_step={peak_step_drain:.6}");
    assert!(
        peak_step_drain < 0.05,
        "single-frame drain fade must stay smooth across callbacks (< 0.05), got {peak_step_drain:.6}"
    );

    // Part C: Exact-boundary drain (ring ends on final frame of callback, next callback empty with draining=true).
    let rb_b = HeapRb::<f32>::new(8_192);
    let (mut prod_b, mut cons_b) = rb_b.split();
    let mut harness_b = PullerHarness::new(DST_RATE);
    let underruns_b = AtomicUsize::new(0);
    let mut out_b = Vec::new();

    for _ in 0..CALLBACK_FRAMES {
        assert!(prod_b.try_push(0.8).is_ok());
    }
    harness_b.render_callback(&mut cons_b, true, CALLBACK_FRAMES, &underruns_b, &mut out_b);
    harness_b.render_callback(&mut cons_b, true, CALLBACK_FRAMES, &underruns_b, &mut out_b);
    assert_eq!(underruns_b.load(Ordering::Relaxed), 0);
    assert_eq!(*out_b.last().expect("non-empty boundary drain output"), 0.0);
    let peak_step_boundary_drain = max_step(&out_b[1..]);
    println!("[boundary_drain] peak_step={peak_step_boundary_drain:.6}");
    assert!(
        peak_step_boundary_drain < 0.05,
        "boundary drain fade must stay smooth across callbacks (< 0.05), got {peak_step_boundary_drain:.6}"
    );
}

/// [TC-AUD-053] [Playback Quality: Recovery Budget & Rebuffer Boundary]
#[test]
fn short_mid_callback_shortage_recovery_rules_and_long_shortage_rebuffer() {
    let fade_budget = fade_samples_for_rate(DST_RATE); // 144 frames = 3 ms

    // Case 1: Regular callback (480 <= 20ms) shortage > 3ms recovers immediately on full next callback.
    {
        let rb = HeapRb::<f32>::new(16_384);
        let (mut prod, mut cons) = rb.split();
        let mut harness = PullerHarness::new(DST_RATE);
        let underruns = AtomicUsize::new(0);
        let mut out = Vec::new();

        let total = CALLBACK_FRAMES * 13 - (fade_budget + 56); // 200 missing frames > 3ms
        for _ in 0..total {
            assert!(prod.try_push(0.7).is_ok());
        }
        for _ in 0..13 {
            harness.render_callback(&mut cons, false, CALLBACK_FRAMES, &underruns, &mut out);
        }
        assert_eq!(underruns.load(Ordering::Relaxed), 1);
        assert!(
            !harness.is_primed(),
            "gate must stay unprimed after mid-callback underrun"
        );

        for _ in 0..CALLBACK_FRAMES {
            assert!(prod.try_push(-0.7).is_ok());
        }
        let before = out.len();
        harness.render_callback(&mut cons, false, CALLBACK_FRAMES, &underruns, &mut out);
        assert!(
            harness.is_primed(),
            "single-callback shortage within callback + fade budget must resume on full callback"
        );
        assert_eq!(cons.occupied_len(), 0);
        assert_eq!(underruns.load(Ordering::Relaxed), 1);
        assert!(
            out[before..].iter().any(|&s| s < -0.5),
            "resumed callback must actually play incoming audio"
        );
        let step = max_step(&out[1..]);
        println!("[recovery_over_3ms_within_budget] max_step={step:.6}");
        assert!(
            step < 0.05,
            "fast resume across polarity inversion must crossfade smoothly (< 0.05), got {step:.6}"
        );
    }

    // Case 2: Regular callback just inside (gap == 480 + 144 = 624): next partial is NOT consumed,
    // then full callback within cumulative budget fast-resumes smoothly.
    {
        let rb = HeapRb::<f32>::new(16_384);
        let (mut prod, mut cons) = rb.split();
        let mut harness = PullerHarness::new(DST_RATE);
        let underruns = AtomicUsize::new(0);
        let mut out = Vec::new();

        let total = CALLBACK_FRAMES * 13 - fade_budget; // 144 missing frames
        for _ in 0..total {
            assert!(prod.try_push(0.7).is_ok());
        }
        for _ in 0..13 {
            harness.render_callback(&mut cons, false, CALLBACK_FRAMES, &underruns, &mut out);
        }
        assert_eq!(underruns.load(Ordering::Relaxed), 1);
        assert!(!harness.is_primed());

        // Next callback has 479 (< 480) -> must NOT resume or consume; cumulative gap reaches 624.
        for _ in 0..(CALLBACK_FRAMES - 1) {
            assert!(prod.try_push(-0.7).is_ok());
        }
        harness.render_callback(&mut cons, false, CALLBACK_FRAMES, &underruns, &mut out);
        assert!(
            !harness.is_primed(),
            "partial next callback must not fast-resume"
        );
        assert_eq!(cons.occupied_len(), CALLBACK_FRAMES - 1);
        assert_eq!(underruns.load(Ordering::Relaxed), 1);

        // One more sample completes a full callback right at cumulative gap == 624 -> fast-resumes.
        assert!(prod.try_push(-0.7).is_ok());
        let before = out.len();
        harness.render_callback(&mut cons, false, CALLBACK_FRAMES, &underruns, &mut out);
        assert!(
            harness.is_primed(),
            "cumulative missing == callback + fade_samples must still fast-resume on full callback"
        );
        assert_eq!(cons.occupied_len(), 0);
        assert_eq!(underruns.load(Ordering::Relaxed), 1);
        assert!(out[before..].iter().any(|&s| s < -0.5));
        let step = max_step(&out[1..]);
        println!("[recovery_regular_just_inside] max_step={step:.6}");
        assert!(
            step < 0.05,
            "resume crossfade must stay < 0.05, got {step:.6}"
        );
    }

    // Case 3: Regular callback just beyond (gap == 480 + 145 = 625) -> expires into 80ms fallback.
    {
        let rb = HeapRb::<f32>::new(16_384);
        let (mut prod, mut cons) = rb.split();
        let mut harness = PullerHarness::new(DST_RATE);
        let underruns = AtomicUsize::new(0);
        let mut out = Vec::new();

        let total = CALLBACK_FRAMES * 13 - (fade_budget + 1); // 145 missing frames
        for _ in 0..total {
            assert!(prod.try_push(0.6).is_ok());
        }
        for _ in 0..13 {
            harness.render_callback(&mut cons, false, CALLBACK_FRAMES, &underruns, &mut out);
        }
        assert_eq!(underruns.load(Ordering::Relaxed), 1);
        assert!(!harness.is_primed());

        // Next callback partial (479 < 480) -> unconsumed, cumulative gap becomes 145 + 480 = 625.
        for _ in 0..(CALLBACK_FRAMES - 1) {
            assert!(prod.try_push(0.6).is_ok());
        }
        harness.render_callback(&mut cons, false, CALLBACK_FRAMES, &underruns, &mut out);
        assert!(!harness.is_primed());
        assert_eq!(cons.occupied_len(), CALLBACK_FRAMES - 1);

        // Full callback (960 < 3840) after window expiry -> must wait for 80ms rebuffer.
        for _ in 0..481 {
            assert!(prod.try_push(0.6).is_ok());
        }
        harness.render_callback(&mut cons, false, CALLBACK_FRAMES, &underruns, &mut out);
        assert!(
            !harness.is_primed(),
            "cumulative gap beyond callback + fade_samples must require 80ms rebuffer"
        );
        assert_eq!(cons.occupied_len(), 960);
        assert_eq!(underruns.load(Ordering::Relaxed), 1);

        // Reaching 80 ms (3840) resumes normally.
        for _ in 0..(3_840 - 960) {
            assert!(prod.try_push(0.6).is_ok());
        }
        harness.render_callback(&mut cons, false, CALLBACK_FRAMES, &underruns, &mut out);
        assert!(harness.is_primed(), "usual 80 ms rebuffer must resume");
        assert_eq!(underruns.load(Ordering::Relaxed), 1);
    }

    // Case 4: Oversized callback (> 20ms, 1024@48k, budget == 2048): just inside vs just beyond.
    {
        const OVERSIZED_FRAMES: usize = 1024;
        // Just inside: 1023 missing + 1024 partial wait = 2047 <= 2048 -> resumes on 2nd 20ms packet.
        let rb = HeapRb::<f32>::new(16_384);
        let (mut prod, mut cons) = rb.split();
        let mut harness = PullerHarness::new(DST_RATE);
        let underruns = AtomicUsize::new(0);
        let mut out = Vec::new();

        let total = OVERSIZED_FRAMES * 6 + 1; // 6145 -> 6 full callbacks + 1 sample (1023 missing)
        for _ in 0..total {
            assert!(prod.try_push(0.6).is_ok());
        }
        for _ in 0..7 {
            harness.render_callback(&mut cons, false, OVERSIZED_FRAMES, &underruns, &mut out);
        }
        assert_eq!(underruns.load(Ordering::Relaxed), 1);
        assert!(!harness.is_primed());

        // One 20ms packet (960 < 1024) -> partial, must NOT consume; cumulative gap = 2047.
        for _ in 0..960 {
            assert!(prod.try_push(0.6).is_ok());
        }
        harness.render_callback(&mut cons, false, OVERSIZED_FRAMES, &underruns, &mut out);
        assert!(!harness.is_primed());
        assert_eq!(cons.occupied_len(), 960);

        // Second 20ms packet (1920 >= 1024, < 3840) -> resumes within 2-callback oversized budget.
        for _ in 0..960 {
            assert!(prod.try_push(0.6).is_ok());
        }
        harness.render_callback(&mut cons, false, OVERSIZED_FRAMES, &underruns, &mut out);
        assert!(
            harness.is_primed(),
            "oversized callback within 2-callback budget must resume once 2 packets fill a callback"
        );
        assert_eq!(cons.occupied_len(), 1920 - OVERSIZED_FRAMES);
        assert_eq!(underruns.load(Ordering::Relaxed), 1);
        assert!(max_step(&out[1..]) < 0.05);

        // Just beyond: 1 missing + 2 partial waits (2049 > 2048) -> falls back to 80ms rebuffer.
        let rb2 = HeapRb::<f32>::new(16_384);
        let (mut prod2, mut cons2) = rb2.split();
        let mut harness2 = PullerHarness::new(DST_RATE);
        let underruns2 = AtomicUsize::new(0);
        let mut out2 = Vec::new();

        for _ in 0..(OVERSIZED_FRAMES * 7 - 1) {
            assert!(prod2.try_push(0.6).is_ok());
        }
        for _ in 0..7 {
            harness2.render_callback(&mut cons2, false, OVERSIZED_FRAMES, &underruns2, &mut out2);
        }
        assert_eq!(underruns2.load(Ordering::Relaxed), 1);
        assert!(!harness2.is_primed());

        for _ in 0..960 {
            assert!(prod2.try_push(0.6).is_ok());
        }
        harness2.render_callback(&mut cons2, false, OVERSIZED_FRAMES, &underruns2, &mut out2);
        assert!(!harness2.is_primed());
        assert_eq!(cons2.occupied_len(), 960);

        for _ in 0..63 {
            assert!(prod2.try_push(0.6).is_ok());
        }
        harness2.render_callback(&mut cons2, false, OVERSIZED_FRAMES, &underruns2, &mut out2);
        assert!(!harness2.is_primed());
        assert_eq!(cons2.occupied_len(), 1023);

        for _ in 0..897 {
            assert!(prod2.try_push(0.6).is_ok());
        }
        harness2.render_callback(&mut cons2, false, OVERSIZED_FRAMES, &underruns2, &mut out2);
        assert!(
            !harness2.is_primed(),
            "oversized callback beyond 2-callback budget must require 80ms rebuffer"
        );
        assert_eq!(cons2.occupied_len(), 1920);
        assert_eq!(underruns2.load(Ordering::Relaxed), 1);

        for _ in 0..(3_840 - 1920) {
            assert!(prod2.try_push(0.6).is_ok());
        }
        harness2.render_callback(&mut cons2, false, OVERSIZED_FRAMES, &underruns2, &mut out2);
        assert!(
            harness2.is_primed(),
            "80ms fallback must resume oversized callback"
        );
        assert_eq!(underruns2.load(Ordering::Relaxed), 1);
    }
}

/// [TC-AUD-054] [Playback Quality: Cutoff Reset Isolation]
#[test]
fn cutoff_reset_clears_fade_and_recovery_state_without_replaying_old_audio() {
    let rb = HeapRb::<f32>::new(16_384);
    let (mut prod, mut cons) = rb.split();
    let mut harness = PullerHarness::new(DST_RATE);
    let underruns = AtomicUsize::new(0);
    let mut out = Vec::new();

    // Trigger a single-frame mid-callback underrun on high-amplitude audio (leaves fade + fast-resume pending).
    let total = CALLBACK_FRAMES * 13 - 1;
    for _ in 0..total {
        assert!(prod.try_push(0.9).is_ok());
    }
    for _ in 0..13 {
        harness.render_callback(&mut cons, false, CALLBACK_FRAMES, &underruns, &mut out);
    }
    assert_eq!(underruns.load(Ordering::Relaxed), 1);

    // Barge-in cutoff reset clears ring and all puller state.
    while cons.try_pop().is_some() {}
    harness.reset();

    // Immediately next callback with empty ring must emit pure silence (no residual old-turn fade).
    let mut post_reset = Vec::new();
    harness.render_callback(
        &mut cons,
        false,
        CALLBACK_FRAMES,
        &underruns,
        &mut post_reset,
    );
    assert!(
        post_reset.iter().all(|&s| s == 0.0),
        "cutoff reset must never replay or fade old audio"
    );

    // Pushing 960 samples (< 120 ms onset prime) must NOT fast-resume after reset.
    for _ in 0..960 {
        assert!(prod.try_push(-0.5).is_ok());
    }
    let mut partial_new = Vec::new();
    harness.render_callback(
        &mut cons,
        false,
        CALLBACK_FRAMES,
        &underruns,
        &mut partial_new,
    );
    assert!(
        !harness.is_primed(),
        "reset must require full 120 ms onset prime"
    );
    assert!(partial_new.iter().all(|&s| s == 0.0));

    // Reaching 120 ms onset prime plays the new turn cleanly with zero positive residue from old turn.
    for _ in 0..(5_760 - 960) {
        assert!(prod.try_push(-0.5).is_ok());
    }
    let mut new_turn = Vec::new();
    harness.render_callback(&mut cons, false, CALLBACK_FRAMES, &underruns, &mut new_turn);
    assert!(harness.is_primed());
    assert!(
        new_turn.iter().all(|&s| (s - (-0.5)).abs() < 1e-6),
        "new turn after reset must start cleanly without old-turn crossfade residue"
    );
}

/// [TC-AUD-055] [Playback Quality: Parametric Geometry Sweep]
#[test]
fn paced_20ms_geometry_sweep_avoids_rebuffer_silence_clicks_and_loss() {
    let mut schedule = vec![(0usize, 160usize)];
    for at_ms in (160..=580).step_by(20) {
        schedule.push((at_ms, 20));
    }

    let mut failures = Vec::new();
    for rate in [44_100u32, 48_000] {
        let fade_budget = fade_samples_for_rate(rate);
        let three_ms = (rate as usize * 3) / 1000;
        let six_ms = (rate as usize * 6) / 1000;

        for frames in [64usize, 128, 256, 441, 480, 512, 960, 1024] {
            let label = format!("sweep_{rate}hz_{frames}f");
            let report = run_scheduled_scenario_with(&label, rate, frames, &schedule);
            let gap_limit = if (frames as u64) * 1000 <= 20 * u64::from(rate) {
                frames + three_ms
            } else {
                frames * 2
            };
            let span_limit = report.pushed_samples + 2 * frames + six_ms;
            let energy_ratio = report.rendered_energy / report.pushed_energy.max(1e-9);

            if report.pushed_samples == 0
                || report.active_duration_frames == 0
                || report.last_active <= report.first_active
                || !report.output.iter().all(|s| s.is_finite())
            {
                failures.push(format!("{label}: invalid or empty signal"));
            }
            if report.max_adjacent_step >= 0.05 {
                failures.push(format!(
                    "{label}: max_step {:.6} >= 0.05",
                    report.max_adjacent_step
                ));
            }
            if report.remaining_in_ring != 0
                || report.active_duration_frames + fade_budget < report.pushed_samples
                || energy_ratio < 0.95
            {
                failures.push(format!(
                    "{label}: audio loss (remaining={}, active={}, pushed={}, energy_ratio={energy_ratio:.4})",
                    report.remaining_in_ring, report.active_duration_frames, report.pushed_samples
                ));
            }
            if report.max_internal_near_zero_frames >= gap_limit {
                failures.push(format!(
                    "{label}: internal gap {} >= limit {gap_limit}",
                    report.max_internal_near_zero_frames
                ));
            }
            if report.active_duration_frames > span_limit {
                failures.push(format!(
                    "{label}: active span {} > limit {span_limit}",
                    report.active_duration_frames
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "geometry sweep failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}
