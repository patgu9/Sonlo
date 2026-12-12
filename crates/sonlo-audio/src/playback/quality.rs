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
    prod: ringbuf::HeapProd<f32>,
    cons: ringbuf::HeapCons<f32>,
    puller: CallbackUnderrunPuller,
    underruns: AtomicUsize,
    output: Vec<f32>,
}

impl PullerHarness {
    fn new(sample_rate: u32, ring_capacity: usize) -> Self {
        let (prod, cons) = HeapRb::<f32>::new(ring_capacity).split();
        Self {
            prod,
            cons,
            puller: CallbackUnderrunPuller::new(sample_rate),
            underruns: AtomicUsize::new(0),
            output: Vec::new(),
        }
    }

    fn push_dc(&mut self, count: usize, value: f32) {
        for _ in 0..count {
            assert!(
                self.prod.try_push(value).is_ok(),
                "ring buffer overflow in test"
            );
        }
    }

    fn push_slice(&mut self, samples: &[f32]) {
        assert_eq!(
            self.prod.push_slice(samples),
            samples.len(),
            "ring buffer overflow in test"
        );
    }

    fn render(&mut self, draining: bool, total_frames: usize) -> &[f32] {
        let start = self.output.len();
        self.puller
            .begin(self.buffered(), draining, total_frames, &self.underruns);
        for _ in 0..total_frames {
            let s = self.puller.next_sample(&mut self.cons, &self.underruns);
            self.output.push(s);
        }
        &self.output[start..]
    }

    fn render_n(&mut self, count: usize, draining: bool, total_frames: usize) {
        for _ in 0..count {
            self.render(draining, total_frames);
        }
    }

    fn cutoff_reset(&mut self) {
        while self.cons.try_pop().is_some() {}
        self.puller.reset();
    }

    fn is_primed(&self) -> bool {
        self.puller.is_primed()
    }

    fn buffered(&self) -> usize {
        self.cons.occupied_len()
    }

    fn underruns(&self) -> usize {
        self.underruns.load(Ordering::Relaxed)
    }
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

fn push_resampled(
    samples: &[f32],
    harness: &mut PullerHarness,
    pushed_samples: &mut usize,
    pushed_energy: &mut f64,
) {
    harness.push_slice(samples);
    *pushed_samples += samples.len();
    *pushed_energy += samples
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum::<f64>();
}

fn run_scenario(
    label: &str,
    dst_rate: u32,
    callback_frames: usize,
    schedule: &[(usize, usize)],
) -> ScenarioReport {
    let mut harness = PullerHarness::new(dst_rate, (dst_rate as usize) * 8);
    let mut resampler = StreamingMonoResampler::new(SRC_RATE, dst_rate);

    let mut src_cursor = 0usize;
    let mut pushed_samples = 0usize;
    let mut pushed_energy = 0.0_f64;
    let mut draining = false;
    let mut next_pkt_idx = 0usize;

    let last_pkt_ms = schedule.last().map_or(0, |&(at_ms, _)| at_ms);
    let mut quiet_callbacks_after_drain = 0usize;

    loop {
        let output_frame = harness.output.len();
        while next_pkt_idx < schedule.len()
            && (schedule[next_pkt_idx].0 as u64) * u64::from(dst_rate)
                <= 1000 * (output_frame as u64)
        {
            let (_, duration_ms) = schedule[next_pkt_idx];
            let count = (SRC_RATE as usize * duration_ms) / 1000;
            let pcm = generate_pcm24k_sine(src_cursor, count);
            src_cursor += count;
            let upsampled = resampler.push(&pcm16_to_f32(&pcm));
            push_resampled(
                &upsampled,
                &mut harness,
                &mut pushed_samples,
                &mut pushed_energy,
            );
            next_pkt_idx += 1;
            if next_pkt_idx == schedule.len() {
                let flushed = resampler.flush();
                push_resampled(
                    &flushed,
                    &mut harness,
                    &mut pushed_samples,
                    &mut pushed_energy,
                );
                draining = true;
            }
        }

        let cb_peak = harness
            .render(draining, callback_frames)
            .iter()
            .map(|s| s.abs())
            .fold(0.0_f32, f32::max);

        if draining && harness.buffered() == 0 && cb_peak < NEAR_ZERO_EPS {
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

    let remaining_in_ring = harness.buffered();
    let underruns = harness.underruns();
    let report = analyze_output(
        harness.output,
        pushed_samples,
        pushed_energy,
        remaining_in_ring,
        underruns,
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
                max_internal_near_zero_frames = max_internal_near_zero_frames.max(cur_run);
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

fn dc_after_mid_callback_underrun(
    frames: usize,
    callbacks: usize,
    shortage: usize,
    level: f32,
) -> PullerHarness {
    let mut h = PullerHarness::new(DST_RATE, 16_384);
    h.push_dc(callbacks * frames - shortage, level);
    h.render_n(callbacks, false, frames);
    assert_eq!(h.underruns(), 1);
    assert!(
        !h.is_primed(),
        "gate must stay unprimed after mid-callback underrun"
    );
    h
}

/// [TC-AUD-049] [Playback Quality: Paced 20ms Chunks]
#[test]
fn paced_20ms_chunks_avoid_rebuffer_dropout_clicks_and_audio_loss() {
    let schedule: Vec<_> = std::iter::once((0, 160))
        .chain((0..10).map(|step| (160 + step * 20, 20)))
        .collect();

    let report = run_scenario("paced_20ms", DST_RATE, CALLBACK_FRAMES, &schedule);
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
    let schedule: Vec<_> = std::iter::once((0, 160))
        .chain((0..6).map(|step| (100 + step * 100, 100)))
        .collect();

    let report = run_scenario("regular_100ms", DST_RATE, CALLBACK_FRAMES, &schedule);

    let mut ref_rs = StreamingMonoResampler::new(SRC_RATE, DST_RATE);
    let mut expected = Vec::new();
    let mut src_cursor = 0usize;
    for &(_, duration_ms) in &schedule {
        let count = (SRC_RATE as usize * duration_ms) / 1000;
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
    let schedule = [
        (0, 160),
        (180, 120),
        (280, 100),
        (380, 100),
        (480, 100),
        (580, 100),
        (680, 100),
    ];

    let report = run_scenario("longer_stall", DST_RATE, CALLBACK_FRAMES, &schedule);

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
    let mut h = dc_after_mid_callback_underrun(CALLBACK_FRAMES, 13, 1, 0.8);
    h.render(false, CALLBACK_FRAMES);
    assert_eq!(
        h.underruns(),
        1,
        "empty callback during rebuffer must not double-count underrun"
    );
    assert_eq!(
        *h.output.last().expect("non-empty output"),
        0.0,
        "fade must reach silence within the next callback"
    );

    h.push_dc(3_840, 0.8);
    h.render(false, CALLBACK_FRAMES);
    let peak_step_underrun = max_step(&h.output[1..]);
    println!("[single_frame_underrun] peak_step={peak_step_underrun:.6}");
    assert!(
        peak_step_underrun < 0.05,
        "single-frame underrun fade + resume must have no jump > 0.05, got {peak_step_underrun:.6}"
    );

    // Parts B & C: Single-frame mid-callback drain and exact-boundary drain fade smoothly with 0 underruns.
    for (label, samples) in [
        ("single_frame_drain", CALLBACK_FRAMES - 1),
        ("boundary_drain", CALLBACK_FRAMES),
    ] {
        let mut hd = PullerHarness::new(DST_RATE, 8_192);
        hd.push_dc(samples, 0.8);
        hd.render_n(2, true, CALLBACK_FRAMES);
        assert_eq!(hd.underruns(), 0);
        assert_eq!(*hd.output.last().expect("non-empty drain output"), 0.0);
        let peak = max_step(&hd.output[1..]);
        println!("[{label}] peak_step={peak:.6}");
        assert!(
            peak < 0.05,
            "{label} fade must stay smooth across callbacks (< 0.05), got {peak:.6}"
        );
    }
}

/// [TC-AUD-053] [Playback Quality: Recovery Budget & Rebuffer Boundary]
#[test]
fn short_mid_callback_shortage_recovery_rules_and_long_shortage_rebuffer() {
    let fade_budget = fade_samples_for_rate(DST_RATE); // 144 frames = 3 ms

    // Case 1: Regular callback (480 <= 20ms) shortage > 3ms recovers immediately on full next callback.
    {
        let mut h = dc_after_mid_callback_underrun(CALLBACK_FRAMES, 13, fade_budget + 56, 0.7);
        h.push_dc(CALLBACK_FRAMES, -0.7);
        let resumed = h.render(false, CALLBACK_FRAMES).to_vec();
        assert!(
            h.is_primed(),
            "single-callback shortage within callback + fade budget must resume on full callback"
        );
        assert_eq!(h.buffered(), 0);
        assert_eq!(h.underruns(), 1);
        assert!(
            resumed.iter().any(|&s| s < -0.5),
            "resumed callback must actually play incoming audio"
        );
        let step = max_step(&h.output[1..]);
        println!("[recovery_over_3ms_within_budget] max_step={step:.6}");
        assert!(
            step < 0.05,
            "fast resume across polarity inversion must crossfade smoothly (< 0.05), got {step:.6}"
        );
    }

    // Case 2: Regular callback just inside (gap == 480 + 144 = 624): next partial NOT consumed,
    // then full callback within cumulative budget fast-resumes smoothly.
    {
        let mut h = dc_after_mid_callback_underrun(CALLBACK_FRAMES, 13, fade_budget, 0.7);
        h.push_dc(CALLBACK_FRAMES - 1, -0.7);
        h.render(false, CALLBACK_FRAMES);
        assert!(!h.is_primed(), "partial next callback must not fast-resume");
        assert_eq!(h.buffered(), CALLBACK_FRAMES - 1);
        assert_eq!(h.underruns(), 1);

        h.push_dc(1, -0.7);
        let resumed = h.render(false, CALLBACK_FRAMES).to_vec();
        assert!(
            h.is_primed(),
            "cumulative missing == callback + fade_samples must still fast-resume on full callback"
        );
        assert_eq!(h.buffered(), 0);
        assert_eq!(h.underruns(), 1);
        assert!(resumed.iter().any(|&s| s < -0.5));
        let step = max_step(&h.output[1..]);
        println!("[recovery_regular_just_inside] max_step={step:.6}");
        assert!(
            step < 0.05,
            "resume crossfade must stay < 0.05, got {step:.6}"
        );
    }

    // Case 3: Regular callback just beyond (gap == 480 + 145 = 625) -> expires into 80ms fallback.
    {
        let mut h = dc_after_mid_callback_underrun(CALLBACK_FRAMES, 13, fade_budget + 1, 0.6);
        h.push_dc(CALLBACK_FRAMES - 1, 0.6);
        h.render(false, CALLBACK_FRAMES);
        assert!(!h.is_primed());
        assert_eq!(h.buffered(), CALLBACK_FRAMES - 1);

        h.push_dc(481, 0.6);
        h.render(false, CALLBACK_FRAMES);
        assert!(
            !h.is_primed(),
            "cumulative gap beyond callback + fade_samples must require 80ms rebuffer"
        );
        assert_eq!(h.buffered(), 960);
        assert_eq!(h.underruns(), 1);

        h.push_dc(3_840 - 960, 0.6);
        h.render(false, CALLBACK_FRAMES);
        assert!(h.is_primed(), "usual 80 ms rebuffer must resume");
        assert_eq!(h.underruns(), 1);
    }

    // Case 4: Oversized callback (> 20ms, 1024@48k, budget == 2048): just inside vs just beyond.
    {
        const OVERSIZED_FRAMES: usize = 1024;
        // Just inside: 1023 missing + 1024 partial wait = 2047 <= 2048 -> resumes on 2nd 20ms packet.
        let mut h = dc_after_mid_callback_underrun(OVERSIZED_FRAMES, 7, OVERSIZED_FRAMES - 1, 0.6);
        h.push_dc(960, 0.6);
        h.render(false, OVERSIZED_FRAMES);
        assert!(!h.is_primed());
        assert_eq!(h.buffered(), 960);

        h.push_dc(960, 0.6);
        h.render(false, OVERSIZED_FRAMES);
        assert!(
            h.is_primed(),
            "oversized callback within 2-callback budget must resume once 2 packets fill a callback"
        );
        assert_eq!(h.buffered(), 1920 - OVERSIZED_FRAMES);
        assert_eq!(h.underruns(), 1);
        assert!(max_step(&h.output[1..]) < 0.05);

        // Just beyond: 1 missing + 2 partial waits (2049 > 2048) -> falls back to 80ms rebuffer.
        let mut h2 = dc_after_mid_callback_underrun(OVERSIZED_FRAMES, 7, 1, 0.6);
        for (push, expect_buffered) in [(960, 960), (63, 1023), (897, 1920)] {
            h2.push_dc(push, 0.6);
            h2.render(false, OVERSIZED_FRAMES);
            assert!(!h2.is_primed());
            assert_eq!(h2.buffered(), expect_buffered);
        }
        assert_eq!(h2.underruns(), 1);

        h2.push_dc(3_840 - 1920, 0.6);
        h2.render(false, OVERSIZED_FRAMES);
        assert!(
            h2.is_primed(),
            "80ms fallback must resume oversized callback"
        );
        assert_eq!(h2.underruns(), 1);
    }
}

/// [TC-AUD-054] [Playback Quality: Cutoff Reset Isolation]
#[test]
fn cutoff_reset_clears_fade_and_recovery_state_without_replaying_old_audio() {
    let mut h = dc_after_mid_callback_underrun(CALLBACK_FRAMES, 13, 1, 0.9);
    h.cutoff_reset();

    assert!(
        h.render(false, CALLBACK_FRAMES).iter().all(|&s| s == 0.0),
        "cutoff reset must never replay or fade old audio"
    );

    h.push_dc(960, -0.5);
    assert!(h.render(false, CALLBACK_FRAMES).iter().all(|&s| s == 0.0));
    assert!(!h.is_primed(), "reset must require full 120 ms onset prime");

    h.push_dc(5_760 - 960, -0.5);
    let new_turn = h.render(false, CALLBACK_FRAMES).to_vec();
    assert!(h.is_primed());
    assert!(
        new_turn.iter().all(|&s| (s - (-0.5)).abs() < 1e-6),
        "new turn after reset must start cleanly without old-turn crossfade residue"
    );
}

/// [TC-AUD-055] [Playback Quality: Parametric Geometry Sweep]
#[test]
fn paced_20ms_geometry_sweep_avoids_rebuffer_silence_clicks_and_loss() {
    let schedule: Vec<_> = std::iter::once((0usize, 160usize))
        .chain((160..=580).step_by(20).map(|at_ms| (at_ms, 20)))
        .collect();

    let mut failures = Vec::new();
    for rate in [44_100u32, 48_000] {
        let fade_budget = fade_samples_for_rate(rate);
        let three_ms = (rate as usize * 3) / 1000;
        let six_ms = (rate as usize * 6) / 1000;

        for frames in [64usize, 128, 256, 441, 480, 512, 960, 1024] {
            let label = format!("sweep_{rate}hz_{frames}f");
            let report = run_scenario(&label, rate, frames, &schedule);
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
