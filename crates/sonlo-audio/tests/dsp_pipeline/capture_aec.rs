use sonlo_audio::capture::{
    is_bluetooth_mic_hint, resolve_capture_plan, resolve_capture_plan_for_capability, AecConfig,
    AecDuckingLevel, AecMode, CaptureBackendKind,
};
use sonlo_audio::devices::{classify_output_route, OutputRouteKind};
use sonlo_audio::platform::{current_aec_capability, PlatformAecCapability};
use sonlo_core::types::SonloError;

fn route(
    name: &str,
    transport: Option<&[u8; 4]>,
    source: Option<&[u8; 4]>,
    jack: Option<bool>,
) -> OutputRouteKind {
    classify_output_route(
        name,
        transport.map(|code| u32::from_be_bytes(*code)),
        source.map(|code| u32::from_be_bytes(*code)),
        jack,
    )
}

/// [TC-AUD-027] Built-in output uses the jack, data source, and device name.
#[test]
fn output_route_builtin_honors_wired_headphones() {
    use OutputRouteKind::{BuiltInSpeaker, Headphones};

    assert_eq!(
        route("Mac", Some(b"bltn"), Some(b"ispk"), None),
        BuiltInSpeaker
    );
    assert_eq!(
        route("Mac", Some(b"bltn"), None, Some(false)),
        BuiltInSpeaker
    );
    assert_eq!(
        route("Mac", Some(b"bltn"), Some(b"hdpn"), Some(false)),
        Headphones
    );
    assert_eq!(
        route("Mac", Some(b"bltn"), Some(b"ispk"), Some(true)),
        Headphones
    );
    for name in ["HEADPHONES", "Wired headset", "Earbuds", "EarPod"] {
        assert_eq!(route(name, Some(b"bltn"), None, None), Headphones, "{name}");
    }
}

/// [TC-AUD-028] Wireless headphones never start automatic voice processing.
#[test]
fn output_route_bluetooth_requires_explicit_speaker_name() {
    use OutputRouteKind::{ExternalSpeaker, Headphones};

    for transport in [b"blue", b"blea"] {
        for name in ["AirPods Max", "Wireless Audio", "Studio Headset"] {
            assert_eq!(
                route(name, Some(transport), None, None),
                Headphones,
                "{name}"
            );
        }
        for name in ["Room SPEAKER", "HomePod mini", "Soundbar"] {
            assert_eq!(
                route(name, Some(transport), None, None),
                ExternalSpeaker,
                "{name}"
            );
        }
    }
}

/// [TC-AUD-029] Wired and network transports use external-speaker defaults.
#[test]
fn output_route_external_transport_checks_headphone_indicators() {
    use OutputRouteKind::{ExternalSpeaker, Headphones};

    for transport in [
        b"hdmi", b"dprt", b"airp", b"thun", b"pci ", b"eavb", b"usb ",
    ] {
        assert_eq!(
            route("Audio Out", Some(transport), None, None),
            ExternalSpeaker,
            "{transport:?}"
        );
        assert_eq!(
            route("Audio Out", Some(transport), None, Some(true)),
            Headphones
        );
    }
    for name in [
        "USB headset",
        "USB headphones",
        "AirPods",
        "EarPods",
        "Earbud",
        "Galaxy Buds",
        "USB IEM",
    ] {
        assert_eq!(route(name, Some(b"usb "), None, None), Headphones, "{name}");
    }
}

/// [TC-AUD-030] Virtual transport wins over names and unknown transport uses name hints.
#[test]
fn output_route_virtual_and_unknown_apply_distinct_rules() {
    use OutputRouteKind::{ExternalSpeaker, Headphones, Unknown, Virtual};

    for transport in [b"virt", b"grup", b"fgrp"] {
        assert_eq!(
            route("Monitor Headphones", Some(transport), None, Some(true)),
            Virtual
        );
    }
    for transport in [None, Some(b"????")] {
        for name in [
            "Studio Monitor",
            "Display",
            "Speaker",
            "HomePod",
            "Soundbar",
        ] {
            assert_eq!(
                route(name, transport, None, None),
                ExternalSpeaker,
                "{name}"
            );
        }
        for name in ["Virtual cable", "BlackHole", "Loopback"] {
            assert_eq!(route(name, transport, None, None), Virtual, "{name}");
        }
        assert_eq!(
            route("Monitor Headphones", transport, None, None),
            Headphones
        );
        assert_eq!(route("Audio Out", transport, None, Some(true)), Headphones);
        assert_eq!(route("Audio Out", transport, None, None), Unknown);
    }
}

/// [TC-AUD-031] All route labels match their serialized names.
#[test]
fn output_route_labels_match_serialized_names() {
    for (route, expected) in [
        (OutputRouteKind::BuiltInSpeaker, "built_in_speaker"),
        (OutputRouteKind::ExternalSpeaker, "external_speaker"),
        (OutputRouteKind::Headphones, "headphones"),
        (OutputRouteKind::Virtual, "virtual"),
        (OutputRouteKind::Unknown, "unknown"),
    ] {
        assert_eq!(route.as_str(), expected);
        assert_eq!(
            serde_json::to_value(route).expect("route serializes"),
            expected
        );
        assert_eq!(route.is_speaker_output(), expected.ends_with("_speaker"));
    }
}

/// [TC-AUD-032] Only automatic macOS speaker capture can fall back to CPAL.
#[test]
fn capture_plan_modes_and_routes_select_backend_and_fallback() {
    use CaptureBackendKind::{Cpal, VoiceProcessingIo};
    use OutputRouteKind::{BuiltInSpeaker, ExternalSpeaker, Headphones, Unknown, Virtual};

    for is_macos in [true, false] {
        for route in [
            BuiltInSpeaker,
            ExternalSpeaker,
            Headphones,
            Virtual,
            Unknown,
        ] {
            for mode in [AecMode::On, AecMode::Auto, AecMode::Off] {
                let aec = AecConfig {
                    mode,
                    ..AecConfig::default()
                };
                let plan = resolve_capture_plan(&aec, route, is_macos);
                let expected = match (is_macos, mode, route) {
                    (false, AecMode::On, _) => {
                        assert!(matches!(plan, Err(SonloError::Audio(_))));
                        continue;
                    }
                    (true, AecMode::On, _) => (VoiceProcessingIo, false),
                    (true, AecMode::Auto, BuiltInSpeaker | ExternalSpeaker) => {
                        (VoiceProcessingIo, true)
                    }
                    _ => (Cpal, false),
                };
                let plan = plan.expect("platform and mode support a capture backend");
                assert_eq!(
                    (plan.backend, plan.allow_fallback_to_cpal),
                    expected,
                    "{mode:?} {route:?} macOS={is_macos}"
                );
                assert!(
                    !plan.reason.is_empty(),
                    "capture plan explains the backend selection"
                );
            }
        }
    }
}

/// [TC-AUD-033] AEC mode accepts case, whitespace, and boolean aliases.
#[test]
fn aec_mode_parse_accepts_aliases_and_rejects_invalid_values() {
    for (values, expected, label) in [
        (["auto", "AUTO", " Auto "], AecMode::Auto, "auto"),
        ([" ON ", "TrUE", "1"], AecMode::On, "on"),
        ([" OFF ", "FaLSE", "0"], AecMode::Off, "off"),
    ] {
        for value in values {
            assert_eq!(AecMode::parse(value), Ok(expected));
        }
        assert_eq!(expected.as_str(), label);
    }
    for invalid in ["", "yes", "enabled", "2"] {
        assert!(matches!(AecMode::parse(invalid), Err(SonloError::Audio(_))));
    }
}

/// [TC-AUD-034] Ducking levels accept canonical labels and reject other inputs.
#[test]
fn ducking_level_parse_accepts_canonical_labels_only() {
    for (value, expected, label) in [
        (" DeFaULT ", AecDuckingLevel::Default, "default"),
        (" MIN ", AecDuckingLevel::Min, "min"),
        (" MiD ", AecDuckingLevel::Mid, "mid"),
        (" MAX ", AecDuckingLevel::Max, "max"),
    ] {
        assert_eq!(AecDuckingLevel::parse(value), Ok(expected));
        assert_eq!(expected.as_str(), label);
    }
    for invalid in ["", "off", "medium", "10"] {
        assert!(matches!(
            AecDuckingLevel::parse(invalid),
            Err(SonloError::Audio(_))
        ));
    }
}

/// [TC-AUD-035] Defaults enable AGC and advanced ducking when auto chooses VPIO.
#[test]
fn aec_config_defaults_enable_automatic_voice_processing_options() {
    assert_eq!(
        AecConfig::default(),
        AecConfig {
            mode: AecMode::Auto,
            agc_enabled: true,
            advanced_ducking: true,
            ducking_level: AecDuckingLevel::Default,
        }
    );
    assert_eq!(
        CaptureBackendKind::VoiceProcessingIo.as_str(),
        "voice_processing_io"
    );
    assert_eq!(CaptureBackendKind::Cpal.as_str(), "cpal");
}

/// [TC-AUD-036] Bluetooth warnings use both the rate boundary and the device name.
#[test]
fn bluetooth_mic_hint_checks_rate_boundary_and_device_names() {
    assert!(is_bluetooth_mic_hint("USB Microphone", 24_000));
    assert!(is_bluetooth_mic_hint("USB Microphone", 23_999));
    assert!(!is_bluetooth_mic_hint("USB Microphone", 24_001));
    assert!(!is_bluetooth_mic_hint("MacBook Pro Microphone", 48_000));
    for name in ["AirPods Pro", "BLUETOOTH Headset", "Hands-Free Audio"] {
        assert!(is_bluetooth_mic_hint(name, 48_000), "{name}");
    }
}

/// [TC-AUD-047] Platform AEC capabilities govern capture plan selection across OS backends.
#[test]
fn capture_plan_capability_matrix_selects_backend_and_rejects_unavailable_aec() {
    use CaptureBackendKind::{Cpal, VoiceProcessingIo};
    use OutputRouteKind::{BuiltInSpeaker, ExternalSpeaker, Headphones, Unknown, Virtual};
    use PlatformAecCapability::{MacOsVoiceProcessingIo, None as NoAec, WindowsWasapiAec};

    for capability in [MacOsVoiceProcessingIo, WindowsWasapiAec, NoAec] {
        for route in [
            BuiltInSpeaker,
            ExternalSpeaker,
            Headphones,
            Virtual,
            Unknown,
        ] {
            for mode in [AecMode::On, AecMode::Auto, AecMode::Off] {
                let aec = AecConfig {
                    mode,
                    ..AecConfig::default()
                };
                let plan = resolve_capture_plan_for_capability(&aec, route, capability);
                let expected = match (mode, capability, route) {
                    (AecMode::Off, _, _) => (Cpal, false),
                    (AecMode::On, MacOsVoiceProcessingIo, _) => (VoiceProcessingIo, false),
                    (AecMode::On, WindowsWasapiAec, _) => {
                        let Err(SonloError::Audio(message)) = plan else {
                            panic!("expected Audio error for On + WindowsWasapiAec, got {plan:?}");
                        };
                        assert_eq!(message, "Windows WASAPI AEC backend is not yet implemented");
                        continue;
                    }
                    (AecMode::On, NoAec, _) => {
                        let Err(SonloError::Audio(message)) = plan else {
                            panic!("expected Audio error for On + None, got {plan:?}");
                        };
                        assert_eq!(message, "AEC mode on requires macOS VoiceProcessingIO");
                        continue;
                    }
                    (AecMode::Auto, MacOsVoiceProcessingIo, BuiltInSpeaker | ExternalSpeaker) => {
                        (VoiceProcessingIo, true)
                    }
                    (AecMode::Auto, MacOsVoiceProcessingIo | WindowsWasapiAec | NoAec, _) => {
                        (Cpal, false)
                    }
                };
                let plan = plan.expect("capability and mode support a capture backend");
                assert_eq!(
                    (plan.backend, plan.allow_fallback_to_cpal),
                    expected,
                    "{mode:?} {route:?} capability={capability:?}"
                );
                assert!(
                    !plan.reason.is_empty(),
                    "capture plan explains the backend selection"
                );
            }
        }
    }
}

/// [TC-AUD-048] Current platform AEC capability reports host OS support and serializes cleanly.
#[test]
fn platform_aec_capability_reports_host_support_and_serializes_snake_case() {
    let expected_host = if cfg!(target_os = "macos") {
        PlatformAecCapability::MacOsVoiceProcessingIo
    } else {
        PlatformAecCapability::None
    };
    assert_eq!(current_aec_capability(), expected_host);

    for (capability, expected_json) in [
        (
            PlatformAecCapability::MacOsVoiceProcessingIo,
            "mac_os_voice_processing_io",
        ),
        (
            PlatformAecCapability::WindowsWasapiAec,
            "windows_wasapi_aec",
        ),
        (PlatformAecCapability::None, "none"),
    ] {
        assert_eq!(
            serde_json::to_value(capability).expect("capability serializes"),
            expected_json
        );
    }
}
