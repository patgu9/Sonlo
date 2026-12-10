use sonlo_audio::devices::{classify_output_route, OutputRouteKind};
use sonlo_audio::manifest::load_device_manifest;
use sonlo_audio::virtual_mic::{
    pcm16_to_f32, resample_linear_mono, JitterPlaybackGate, StreamingVirtualMicPipeline,
};

fn fourcc(code: [u8; 4]) -> u32 {
    u32::from_be_bytes(code)
}

/// [TC-AUD-043] [Virtual Mic Sink-Only Pin]
#[test]
fn streaming_virtual_mic_sink_only_resamples_pauses_and_flushes_cleanly() {
    let manifest = load_device_manifest().expect("device manifest loads");
    let pipeline = StreamingVirtualMicPipeline::start(&manifest, false, true)
        .expect("sink-only pipeline starts");

    assert_eq!(pipeline.route(), "sink_only (offline mock)");
    assert!(pipeline.is_drained());
    assert_eq!(pipeline.pending_output_samples(), 0);

    let initial = pipeline.stats();
    assert_eq!(initial.route, "sink_only (offline mock)");
    assert_eq!(initial.output_sample_rate, 48_000);
    assert_eq!(initial.pushed_output_samples, 0);
    assert_eq!(initial.output_underruns, 0);
    assert_eq!(initial.loopback_captured_samples, 0);
    assert_eq!(initial.loopback_peak, 0.0);

    // Empty input is a no-op.
    pipeline.push_pcm24k_mono(&[]);
    assert_eq!(pipeline.stats().pushed_output_samples, 0);

    // Push 200 ms @ 24 kHz (4800 samples) -> upsampled to 48 kHz.
    let pcm_24k: Vec<i16> = (0..4_800)
        .map(|i| (((i % 64) as i16) - 32).saturating_mul(256))
        .collect();
    pipeline.push_pcm24k_mono(&pcm_24k);

    let pushed_after_push = pipeline.stats().pushed_output_samples;
    assert!(
        pushed_after_push > pcm_24k.len(),
        "expected 24 kHz -> 48 kHz upsample to push more than {} samples, got {pushed_after_push}",
        pcm_24k.len()
    );

    // 150 ms pause at 48 kHz = 7200 samples, plus any flushed resampler tail.
    let expected_pause_samples = (48_000usize * 150) / 1000;
    pipeline.finish_turn_boundary(150);
    let pushed_after_first_boundary = pipeline.stats().pushed_output_samples;
    assert!(
        pushed_after_first_boundary >= pushed_after_push + expected_pause_samples,
        "expected at least {} samples after finish_turn_boundary(150), got {pushed_after_first_boundary}",
        pushed_after_push + expected_pause_samples
    );

    // A second turn boundary with no new audio adds exactly the 150 ms pause samples.
    pipeline.finish_turn_boundary(150);
    assert_eq!(
        pipeline.stats().pushed_output_samples,
        pushed_after_first_boundary + expected_pause_samples
    );

    pipeline.flush_barge_in();
    assert!(pipeline.is_drained());
    assert_eq!(pipeline.pending_output_samples(), 0);
    let final_stats = pipeline.stats();
    assert_eq!(final_stats.output_underruns, 0);
    assert_eq!(final_stats.loopback_captured_samples, 0);
    assert_eq!(final_stats.loopback_peak, 0.0);
}

/// [TC-AUD-044] [Jitter Gate 48k Pin]
#[test]
fn jitter_playback_gate_48k_pins_onset_rebuffer_draining_and_reset() {
    let mut gate = JitterPlaybackGate::for_sample_rate(48_000);
    assert!(!gate.is_primed());

    // Onset priming threshold: 120 ms @ 48 kHz = 5760 samples.
    assert_eq!(gate.should_play(0, false), (false, false));
    assert!(!gate.is_primed());
    assert_eq!(gate.should_play(5_759, false), (false, false));
    assert!(!gate.is_primed());
    assert_eq!(gate.should_play(5_760, false), (true, false));
    assert!(gate.is_primed());

    // Once primed, any positive sample count continues playing.
    assert_eq!(gate.should_play(1, false), (true, false));
    assert!(gate.is_primed());

    // Mid-stream underrun (0 samples while !draining) reports underrun and arms 80 ms rebuffer (3840).
    assert_eq!(gate.should_play(0, false), (false, true));
    assert!(!gate.is_primed());
    assert_eq!(gate.should_play(3_839, false), (false, false));
    assert!(!gate.is_primed());
    assert_eq!(gate.should_play(3_840, false), (true, false));
    assert!(gate.is_primed());

    // Normal drain completion does not count as an underrun and resets has_played_once.
    assert_eq!(gate.should_play(0, true), (false, false));
    assert!(!gate.is_primed());
    assert_eq!(gate.should_play(3_840, false), (false, false));
    assert!(!gate.is_primed());

    // Draining releases short utterances immediately below the onset threshold.
    assert_eq!(gate.should_play(1, true), (true, false));
    assert!(gate.is_primed());

    // After mid-stream underrun, reset() restores full onset threshold (5760) instead of rebuffer (3840).
    assert_eq!(gate.should_play(0, false), (false, true));
    assert!(!gate.is_primed());
    gate.reset();
    assert!(!gate.is_primed());
    assert_eq!(gate.should_play(3_840, false), (false, false));
    assert_eq!(gate.should_play(5_759, false), (false, false));
    assert_eq!(gate.should_play(5_760, false), (true, false));
    assert!(gate.is_primed());
}

/// [TC-AUD-045] [Resampler & PCM16 Math Pin]
#[test]
fn linear_resampler_and_pcm16_conversion_pin_exact_boundary_outputs() {
    assert!(pcm16_to_f32(&[]).is_empty());
    let pcm_f32 = pcm16_to_f32(&[i16::MIN, -16_384, 0, 16_384, i16::MAX]);
    let expected_pcm = [-1.0_f32, -0.5, 0.0, 0.5, 32_767.0 / 32_768.0];
    assert_eq!(pcm_f32.len(), expected_pcm.len());
    for (actual, expected) in pcm_f32.iter().zip(expected_pcm.iter()) {
        assert!(
            (actual - expected).abs() < 1e-6,
            "pcm16_to_f32 mismatch: got {actual}, expected {expected}"
        );
    }

    assert!(resample_linear_mono(&[], 24_000, 48_000).is_empty());
    assert!(resample_linear_mono(&[0.25, -0.25], 0, 48_000).is_empty());
    assert!(resample_linear_mono(&[0.25, -0.25], 24_000, 0).is_empty());

    let same_rate = resample_linear_mono(&[0.25, -0.5, 0.75], 48_000, 48_000);
    assert_eq!(same_rate, vec![0.25, -0.5, 0.75]);

    let upsampled = resample_linear_mono(&[0.0, 1.0, -1.0], 24_000, 48_000);
    let expected_up = [0.0_f32, 0.5, 1.0, 0.0, -1.0, -1.0];
    assert_eq!(upsampled.len(), expected_up.len());
    for (actual, expected) in upsampled.iter().zip(expected_up.iter()) {
        assert!(
            (actual - expected).abs() < 1e-6,
            "24k->48k upsample mismatch: got {actual}, expected {expected}"
        );
    }
}

/// [TC-AUD-046] [Output Route Classification Pin]
#[test]
fn classify_output_route_pins_macos_fourcc_and_fallback_name_keywords() {
    use OutputRouteKind::{BuiltInSpeaker, ExternalSpeaker, Headphones, Unknown, Virtual};

    // macOS CoreAudio FourCC codes.
    assert_eq!(
        classify_output_route("MacBook Pro", Some(fourcc(*b"bltn")), None, None),
        BuiltInSpeaker
    );
    assert_eq!(
        classify_output_route(
            "MacBook Pro",
            Some(fourcc(*b"bltn")),
            Some(fourcc(*b"hdpn")),
            None
        ),
        Headphones
    );
    assert_eq!(
        classify_output_route("AirPods Pro", Some(fourcc(*b"blue")), None, None),
        Headphones
    );
    assert_eq!(
        classify_output_route("Desk Speaker", Some(fourcc(*b"blue")), None, None),
        ExternalSpeaker
    );
    assert_eq!(
        classify_output_route("Audio Bridge", Some(fourcc(*b"virt")), None, None),
        Virtual
    );
    assert_eq!(
        classify_output_route("USB DAC", Some(fourcc(*b"usb ")), None, None),
        ExternalSpeaker
    );
    assert_eq!(
        classify_output_route("USB Headphones", Some(fourcc(*b"usb ")), None, None),
        Headphones
    );

    // Fallback name keywords when no transport FourCC is provided.
    assert_eq!(
        classify_output_route("Headphones", None, None, None),
        Headphones
    );
    assert_eq!(
        classify_output_route("Speaker", None, None, None),
        ExternalSpeaker
    );
    assert_eq!(
        classify_output_route("BlackHole", None, None, None),
        Virtual
    );
    assert_eq!(
        classify_output_route("Unrecognized Audio Sink", None, None, None),
        Unknown
    );
}
