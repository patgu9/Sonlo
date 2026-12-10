use std::f32::consts::PI;

use sonlo_audio::devices::{
    enumerate_cpal_input_devices, extract_channel_zero, inspect_default_output_device,
    qualify_input_devices, AudioDeviceInfo, DeviceQualificationError,
};
use sonlo_audio::manifest::load_device_manifest;
use sonlo_audio::resampler::StreamingMonoResampler;

/// [TC-AUD-013] [Anti-Aliasing Resampler]
#[test]
fn resampler_48k_to_16k_attenuates_aliasing_and_preserves_odd_callback_continuity() {
    let n_48k = 48_000 / 2;
    let high_freq: Vec<f32> = (0..n_48k)
        .map(|i| 0.8 * (2.0 * PI * 12_000.0 * (i as f32 / 48_000.0)).sin())
        .collect();
    let mut rs = StreamingMonoResampler::new(48_000, 16_000);
    let mut out_hf = Vec::new();
    for block in high_freq.chunks(512) {
        out_hf.extend(rs.push(block));
    }
    out_hf.extend(rs.flush());
    let steady = &out_hf[200..out_hf.len().saturating_sub(200)];
    let hf_rms = (steady.iter().map(|x| x * x).sum::<f32>() / steady.len() as f32).sqrt();
    assert!(
        hf_rms < 0.02,
        "12 kHz ultrasonic signal should be strongly anti-aliased below 0.02 RMS, got {hf_rms}"
    );

    let speech_1k: Vec<f32> = (0..n_48k)
        .map(|i| 0.5 * (2.0 * PI * 1_000.0 * (i as f32 / 48_000.0)).sin())
        .collect();
    let mut out_1k = Vec::new();
    for block in speech_1k.chunks(512) {
        out_1k.extend(rs.push(block));
    }
    out_1k.extend(rs.flush());
    let expected_len = n_48k / 3;
    assert!(
        (out_1k.len() as isize - expected_len as isize).abs() <= 128,
        "expected ~{expected_len} samples after flush, got {}",
        out_1k.len()
    );
    let steady_1k = &out_1k[200..out_1k.len().saturating_sub(200)];
    let rms_1k = (steady_1k.iter().map(|x| x * x).sum::<f32>() / steady_1k.len() as f32).sqrt();
    assert!(
        (rms_1k - 0.3535).abs() < 0.03,
        "1 kHz passband tone RMS should be ~0.3535, got {rms_1k}"
    );
}

/// [TC-AUD-014] [TR11] [TR24] [TR27] [F1-AC1] [F1-AC2]
#[test]
fn device_manifest_excludes_self_mirror_and_aggregate_loopback_and_picks_ch0() {
    let manifest = load_device_manifest().expect("mock-manifest or generated manifest loads");
    assert!(!manifest.duplex_fallback_allowed);

    let devices = vec![
        AudioDeviceInfo {
            uid: "BuiltInMicrophoneDevice".into(),
            name: "MacBook Pro Microphone".into(),
            is_default_input: false,
            is_aggregate: false,
            sub_device_uids: vec![],
        },
        AudioDeviceInfo {
            uid: manifest.main_device_uid.clone(),
            name: manifest.visible_device_name.clone(),
            is_default_input: false,
            is_aggregate: false,
            sub_device_uids: vec![],
        },
        AudioDeviceInfo {
            uid: manifest.mirror_device_uid.clone(),
            name: manifest.hidden_writer_name.clone(),
            is_default_input: false,
            is_aggregate: false,
            sub_device_uids: vec![],
        },
        AudioDeviceInfo {
            uid: "AggDevice_001".into(),
            name: "Multi-Mic Aggregate".into(),
            is_default_input: true,
            is_aggregate: true,
            sub_device_uids: vec![
                "BuiltInMicrophoneDevice".into(),
                manifest.main_device_uid.clone(),
            ],
        },
    ];

    let qualified = qualify_input_devices(&devices, &manifest);
    assert_eq!(qualified.physical_mics.len(), 1);
    assert_eq!(qualified.physical_mics[0].uid, "BuiltInMicrophoneDevice");
    assert_eq!(
        qualified.default_input_error,
        Some(DeviceQualificationError::LoopbackAggregateDetected {
            device_uid: "AggDevice_001".into()
        })
    );

    let inverted_stereo = vec![0.5_f32, -0.5, 0.4, -0.4, 0.3, -0.3];
    let mono = extract_channel_zero(&inverted_stereo, 2);
    assert_eq!(mono, vec![0.5_f32, 0.4, 0.3]);
}

/// [TC-AUD-047] Device enumeration stays safe after an earlier enumerating thread exits and across concurrent callers.
#[test]
fn device_enumeration_across_exited_and_concurrent_threads_stays_safe() {
    let first = std::thread::spawn(|| {
        let _inputs = enumerate_cpal_input_devices();
        let _output = inspect_default_output_device();
    });
    first
        .join()
        .expect("initial device enumeration thread should not panic");

    let handles: Vec<_> = (0..4)
        .map(|_| {
            std::thread::spawn(|| {
                let _inputs = enumerate_cpal_input_devices();
                let _output = inspect_default_output_device();
            })
        })
        .collect();

    for handle in handles {
        handle
            .join()
            .expect("concurrent device enumeration thread should not panic");
    }
}
