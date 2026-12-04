use sonlo_audio::cutoff::{DownlinkPipeline, OrderedTurnAudioQueue};
use sonlo_audio::devices::extract_channel_zero;
use sonlo_audio::passthrough::PassthroughBuffer;
use sonlo_audio::preroll::{PreRollConfig, RollingPreRollEngine, SpeechDecision};
use sonlo_audio::resampler::StreamingMonoResampler;
use sonlo_audio::virtual_mic::pcm16_to_f32;
use sonlo_audio::wav::read_pcm16_wav;

use crate::common::{
    load_fixture_mono_f32, load_tts_manifest, read_interleaved_pcm16_wav, rms_f32, rms_i16,
    tts_fixtures_dir,
};

/// [TC-AUD-015] [TTS Fixture Manifest]
#[test]
fn manifest_and_all_generated_wav_fixtures_are_valid() {
    let manifest = load_tts_manifest();
    assert_eq!(manifest.schema_version, 1);
    assert_eq!(manifest.fixture_count, manifest.fixtures.len());
    assert!(
        manifest.fixture_count >= 12,
        "expected comprehensive TTS fixture suite (>= 12 files), got {}",
        manifest.fixture_count
    );

    for f in &manifest.fixtures {
        let path = tts_fixtures_dir().join(&f.file);
        assert!(path.exists(), "missing TTS fixture: {}", path.display());

        let (sr, mono) = read_pcm16_wav(&path)
            .unwrap_or_else(|e| panic!("read_pcm16_wav failed for {}: {e}", f.file));
        assert!(!f.category.is_empty(), "empty category for {}", f.id);
        let (raw_sr, raw_ch, _) = read_interleaved_pcm16_wav(&path);
        assert_eq!(
            raw_sr, f.sample_rate,
            "raw sample rate mismatch for {}",
            f.id
        );
        assert_eq!(raw_ch, f.channels, "channel count mismatch for {}", f.id);
        assert_eq!(sr, f.sample_rate, "sample rate mismatch for {}", f.id);
        let actual_dur_ms = (mono.len() as u64 * 1000) / u64::from(sr);
        assert!(
            actual_dur_ms.abs_diff(f.duration_ms) <= 5,
            "duration mismatch for {}: manifest={}ms actual={}ms",
            f.id,
            f.duration_ms,
            actual_dur_ms
        );

        let actual_rms = rms_i16(&mono);
        assert!(
            (actual_rms - f.ch0_rms).abs() < 0.005,
            "RMS mismatch for {}: manifest={} actual={}",
            f.id,
            f.ch0_rms,
            actual_rms
        );

        if f.expected_speech_confirmed {
            assert!(
                actual_rms > 0.008,
                "speech fixture {} has unexpectedly low RMS ({actual_rms})",
                f.id
            );
        }
    }
}

/// [TC-AUD-016] [F2-AC2] [F3-AC2] [TR23]
#[test]
fn multilingual_tts_utterances_confirm_speech_and_chunk_cleanly() {
    let speech_fixtures = [
        "01_zh_meeting_release.wav",
        "02_zh_short_confirm_hao.wav",
        "04_zh_en_codemix_api.wav",
        "05_en_echo_target_lang.wav",
        "06_ja_document_share.wav",
        "07_ko_schedule_confirm.wav",
    ];

    for (idx, filename) in speech_fixtures.iter().enumerate() {
        let (sr, samples) = load_fixture_mono_f32(filename);
        assert_eq!(sr, 16_000, "{filename} must be native 16 kHz");

        let mut engine = RollingPreRollEngine::new(PreRollConfig::default_16k());
        engine.begin_press((idx + 1) as u64);

        let mut streamed_chunks = Vec::<Vec<i16>>::new();
        for block in samples.chunks(320) {
            streamed_chunks.extend(engine.push_samples(block));
        }
        for ch in &streamed_chunks {
            assert_eq!(
                ch.len(),
                640,
                "{filename}: in-flight uplink chunk must be exact 40 ms (640 samples)"
            );
        }

        let finish = engine.finish_press(engine.current_cap_seq());
        assert_eq!(
            finish.decision,
            SpeechDecision::ConfirmedSpeech,
            "{filename}: real TTS speech must confirm"
        );

        let mut full_uplink = Vec::<i16>::new();
        for ch in streamed_chunks {
            full_uplink.extend(ch);
        }
        for ch in finish.trailing_chunks {
            full_uplink.extend(ch);
        }
        assert_eq!(full_uplink.len(), finish.total_uplink_samples);
        assert!(full_uplink.len() >= samples.len() / 2);
        assert!(rms_i16(&full_uplink) > 0.03);
    }
}

/// [TC-AUD-016] [P0-5] [TR23]
#[test]
fn two_seconds_silence_then_soft_tts_yes_overwrites_stale_silence() {
    let (sr, samples) = load_fixture_mono_f32("03_en_short_yes_after_2s_silence.wav");
    assert_eq!(sr, 16_000);
    assert!(samples.len() > 16_000 * 2);

    let mut engine = RollingPreRollEngine::new(PreRollConfig::default_16k());
    engine.begin_press(3);

    let mut streamed = Vec::<i16>::new();
    let mut emitted_during_first_1800ms = 0usize;
    let mut processed = 0usize;

    for block in samples.chunks(320) {
        let chunks = engine.push_samples(block);
        processed += block.len();
        for ch in chunks {
            if processed <= 16_000 * 18 / 10 {
                emitted_during_first_1800ms += ch.len();
            }
            streamed.extend(ch);
        }
    }

    assert_eq!(emitted_during_first_1800ms, 0);

    let finish = engine.finish_press(engine.current_cap_seq());
    for ch in finish.trailing_chunks {
        streamed.extend(ch);
    }

    assert_eq!(finish.decision, SpeechDecision::ConfirmedSpeech);
    assert!(streamed.len() <= 16_000 * 12 / 10);
    assert!(streamed.len() >= 16_000 * 25 / 100);
    assert!(rms_i16(&streamed) > 0.015);
}

/// [TC-AUD-016] [F3-E4] [TR23]
#[test]
fn negative_keyclick_and_quiet_tap_fixture_silently_discarded() {
    let (sr, samples) = load_fixture_mono_f32("12_edge_keyclick_and_quiet_tap.wav");
    assert_eq!(sr, 16_000);

    let mut engine = RollingPreRollEngine::new(PreRollConfig::default_16k());
    engine.begin_press(12);

    let mut emitted_chunks = 0usize;
    for block in samples.chunks(320) {
        emitted_chunks += engine.push_samples(block).len();
    }
    let finish = engine.finish_press(engine.current_cap_seq());

    assert_eq!(emitted_chunks, 0);
    assert_eq!(finish.decision, SpeechDecision::SilentDiscard);
    assert!(finish.trailing_chunks.is_empty());
    assert_eq!(finish.total_uplink_samples, 0);
}

/// [TC-AUD-017] [Anti-Aliasing Resampler]
#[test]
fn resampler_48khz_and_44k1_tts_captures_confirm_speech_at_16khz() {
    for (press_id, filename, expected_sr) in [
        (8u64, "08_zh_48khz_mic_capture.wav", 48_000u32),
        (9u64, "09_en_44k1_mic_capture.wav", 44_100u32),
    ] {
        let (sr, raw_f32) = load_fixture_mono_f32(filename);
        assert_eq!(sr, expected_sr);
        let input_rms = rms_f32(&raw_f32);

        let mut resampler = StreamingMonoResampler::new(sr, 16_000);
        let mut resampled_16k = Vec::new();
        for cb in raw_f32.chunks(512) {
            resampled_16k.extend(resampler.push(cb));
        }
        resampled_16k.extend(resampler.flush());

        let expected_16k_len = (raw_f32.len() as f64 * 16_000.0 / f64::from(sr)).round() as isize;
        assert!((resampled_16k.len() as isize - expected_16k_len).abs() <= 256);

        let resampled_rms = rms_f32(&resampled_16k);
        assert!((resampled_rms - input_rms).abs() / input_rms < 0.15);

        let mut engine = RollingPreRollEngine::new(PreRollConfig::default_16k());
        engine.begin_press(press_id);
        for block in resampled_16k.chunks(320) {
            let _ = engine.push_samples(block);
        }
        let finish = engine.finish_press(engine.current_cap_seq());
        assert_eq!(finish.decision, SpeechDecision::ConfirmedSpeech);
        assert!(finish.total_uplink_samples > 16_000 / 2);
    }
}

/// [TC-AUD-017] [TR11]
#[test]
fn out_of_phase_stereo_tts_survives_channel_zero_extraction() {
    let path = tts_fixtures_dir().join("10_zh_stereo_inverted_phase.wav");
    let (sr, channels, interleaved_i16) = read_interleaved_pcm16_wav(&path);
    assert_eq!(sr, 48_000);
    assert_eq!(channels, 2);

    let stereo_f32 = pcm16_to_f32(&interleaved_i16);
    let naive_mix: Vec<f32> = stereo_f32
        .chunks_exact(2)
        .map(|lr| f32::midpoint(lr[0], lr[1]))
        .collect();
    assert!(rms_f32(&naive_mix) < 0.0005);

    let ch0 = extract_channel_zero(&stereo_f32, 2);
    assert!(rms_f32(&ch0) > 0.08);

    let (wav_sr, wav_mono) = read_pcm16_wav(&path).expect("read stereo wav as ch0");
    assert_eq!(wav_sr, 48_000);
    assert_eq!(wav_mono.len(), ch0.len());
    assert!(rms_i16(&wav_mono) > 0.08);

    let mut rs = StreamingMonoResampler::new(48_000, 16_000);
    let mut pcm_16k = rs.push(&ch0);
    pcm_16k.extend(rs.flush());

    let mut engine = RollingPreRollEngine::new(PreRollConfig::default_16k());
    engine.begin_press(10);
    for b in pcm_16k.chunks(320) {
        let _ = engine.push_samples(b);
    }
    let finish = engine.finish_press(engine.current_cap_seq());
    assert_eq!(finish.decision, SpeechDecision::ConfirmedSpeech);
}

/// [TC-AUD-017] [TR7]
#[test]
fn pre_press_isolation_and_multi_clause_utterance_with_mid_pause() {
    let (_, pre_press_speech) = load_fixture_mono_f32("01_zh_meeting_release.wav");
    let (sr, long_speech) = load_fixture_mono_f32("11_zh_long_with_pause.wav");
    assert_eq!(sr, 16_000);
    assert!(long_speech.len() > 16_000 * 4);

    let mut engine = RollingPreRollEngine::new(PreRollConfig::default_16k());

    assert!(engine.push_samples(&pre_press_speech[..3200]).is_empty());
    assert_eq!(engine.current_cap_seq(), 0);
    assert!(!engine.is_speech_confirmed());

    engine.begin_press(11);
    let mut emitted_samples = 0usize;
    for block in long_speech.chunks(320) {
        for ch in engine.push_samples(block) {
            emitted_samples += ch.len();
        }
    }
    let finish = engine.finish_press(engine.current_cap_seq());
    for ch in &finish.trailing_chunks {
        emitted_samples += ch.len();
    }

    assert_eq!(finish.decision, SpeechDecision::ConfirmedSpeech);
    assert_eq!(emitted_samples, finish.total_uplink_samples);
    assert!(emitted_samples >= long_speech.len() - 4800);
}

/// [TC-AUD-018] [TR10] [F3-AC4]
#[test]
fn passthrough_anti_reread_and_ordered_multi_turn_fifo_cutoff_with_tts() {
    let (sr, speech_48k) = load_fixture_mono_f32("08_zh_48khz_mic_capture.wav");
    assert_eq!(sr, 48_000);
    let mut pt = PassthroughBuffer::new(48_000, 60, 400);

    let voiced_start = 48_000 / 4;
    let b1 = &speech_48k[voiced_start..voiced_start + 1200];
    let b2 = &speech_48k[voiced_start + 1200..voiced_start + 2400];
    pt.push_prebuffer(1000, b1);
    pt.push_prebuffer(1025, b2);

    let forwarded = pt.drain_prebuffer_after(1025);
    assert_eq!(forwarded.len(), b2.len());
    assert!((forwarded[0] - b2[0]).abs() < 1e-6);

    pt.push_live(&speech_48k[voiced_start + 2400..voiced_start + 7200]);
    assert!(pt.live_len() > 0);
    pt.drain_on_exit();
    assert_eq!(pt.live_len(), 0);

    let (_, t1_pcm) = read_pcm16_wav(tts_fixtures_dir().join("01_zh_meeting_release.wav")).unwrap();
    let (_, t2_pcm) = read_pcm16_wav(tts_fixtures_dir().join("06_ja_document_share.wav")).unwrap();

    let mut queue = OrderedTurnAudioQueue::new();
    let mut pipe = DownlinkPipeline::new(24_000, 48_000, 16_384);

    queue.enqueue_turn(1);
    queue.enqueue_turn(2);

    let t1_start = t1_pcm
        .iter()
        .position(|&s| s.unsigned_abs() > 4000)
        .unwrap_or(0);
    let t1_slice = t1_pcm[t1_start..(t1_start + 4800).min(t1_pcm.len())].to_vec();
    let t2_slice = t2_pcm[1600..6400].to_vec();

    let ready_t1 = queue.push_audio(1, t1_slice);
    assert_eq!(ready_t1.len(), 1);
    assert!(pipe.push_model_audio(1, &ready_t1[0]));

    let ready_t2 = queue.push_audio(2, t2_slice.clone());
    assert!(ready_t2.is_empty());
    assert_eq!(queue.buffered_chunks_for(2), 1);

    let mut frame = vec![0.0_f32; 1024];
    let n = pipe.consumer_read_frame(&mut frame);
    assert!(n > 0 && rms_f32(&frame) > 0.01);

    let released = queue.mark_turn_complete(1);
    assert_eq!(released.len(), 1);
    assert_eq!(released[0].0, 2);
    assert_eq!(released[0].1[0], t2_slice);
    assert_eq!(queue.head_turn_gen(), Some(2));

    queue.clear_all();
    pipe.abort_turn_and_reset_dsp(1, 3);
    let mut after_cutoff = vec![1.0_f32; 512];
    let _ = pipe.consumer_read_frame(&mut after_cutoff);
    assert!(after_cutoff.iter().all(|&s| s == 0.0));
}
