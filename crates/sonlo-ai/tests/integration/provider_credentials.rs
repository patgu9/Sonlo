use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::Message;
use zeroize::Zeroizing;

use sonlo_ai::client::{
    AiClientConfig, AiError, AiLiveClient, AiProviderKind, DEFAULT_LIVE_WS_URL,
};
use sonlo_ai::credentials::{
    inspect_all_providers_with_lookup, parse_dotenv_str, resolve_provider_api_key_with_lookup,
    CredentialError, CredentialSource,
};
use sonlo_ai::{resolve_provider_endpoint_url, resolve_provider_endpoint_url_with_lookup};
use sonlo_core::traits::{EndpointingMode, RealtimeTranslator, TranslatorEvent};

/// [TC-AI-008] [F2-AC1] [Credentials]
#[test]
fn provider_scoped_credentials_enforce_strict_isolation_and_precedence() {
    assert_eq!(
        AiProviderKind::parse("gemini").unwrap(),
        AiProviderKind::GeminiLive
    );
    assert_eq!(
        AiProviderKind::parse("gemini-live").unwrap(),
        AiProviderKind::GeminiLive
    );
    assert_eq!(
        AiProviderKind::parse("microsoft").unwrap(),
        AiProviderKind::MicrosoftSpeech
    );
    assert_eq!(
        AiProviderKind::parse("azure-speech").unwrap(),
        AiProviderKind::MicrosoftSpeech
    );
    assert_eq!(
        AiProviderKind::parse("openai").unwrap(),
        AiProviderKind::OpenAiRealtime
    );
    assert_eq!(
        AiProviderKind::parse("custom").unwrap(),
        AiProviderKind::CustomLiveWs
    );
    assert!(AiProviderKind::parse("unknown-vendor").is_err());

    let dotenv_map = parse_dotenv_str(
        r#"
        # Comment line
        GEMINI_API_KEY="gem-secret-001"
        AZURE_SPEECH_KEY=ms-secret-002
        AZURE_SPEECH_REGION=eastus
        "#,
    );
    let env_path = Path::new(".env");

    let gem = resolve_provider_api_key_with_lookup(
        AiProviderKind::GeminiLive,
        None,
        false,
        |_| None,
        Some((env_path, &dotenv_map)),
    )
    .expect("gemini key from dotenv");
    assert_eq!(gem.key.as_str(), "gem-secret-001");
    assert_eq!(
        gem.source,
        CredentialSource::DotEnv {
            path: env_path.to_path_buf(),
            key: "GEMINI_API_KEY",
        }
    );

    let ms = resolve_provider_api_key_with_lookup(
        AiProviderKind::MicrosoftSpeech,
        None,
        false,
        |_| None,
        Some((env_path, &dotenv_map)),
    )
    .expect("microsoft key from dotenv");
    assert_eq!(ms.key.as_str(), "ms-secret-002");
    assert_eq!(
        ms.source,
        CredentialSource::DotEnv {
            path: env_path.to_path_buf(),
            key: "AZURE_SPEECH_KEY",
        }
    );

    let oai_err = resolve_provider_api_key_with_lookup(
        AiProviderKind::OpenAiRealtime,
        None,
        false,
        |_| None,
        Some((env_path, &dotenv_map)),
    )
    .expect_err("openai must fail when only gemini & microsoft keys exist");
    assert!(matches!(
        oai_err,
        CredentialError::Missing {
            provider: "openai",
            ..
        }
    ));

    let gem_override = resolve_provider_api_key_with_lookup(
        AiProviderKind::GeminiLive,
        None,
        false,
        |k| match k {
            "SONLO_GEMINI_API_KEY" => Some(Zeroizing::new("sonlo-gem-override".into())),
            "GEMINI_API_KEY" => Some(Zeroizing::new("env-gem-fallback".into())),
            _ => None,
        },
        Some((env_path, &dotenv_map)),
    )
    .expect("sonlo-scoped gemini override");
    assert_eq!(gem_override.key.as_str(), "sonlo-gem-override");
    assert_eq!(
        gem_override.source,
        CredentialSource::ProcessEnv("SONLO_GEMINI_API_KEY")
    );

    let legacy_err = resolve_provider_api_key_with_lookup(
        AiProviderKind::MicrosoftSpeech,
        None,
        false,
        |k| (k == "SONLO_AI_API_KEY").then(|| Zeroizing::new("old-generic-key".into())),
        None,
    )
    .expect_err("legacy SONLO_AI_API_KEY must not be silently shared across providers");
    assert!(matches!(
        legacy_err,
        CredentialError::LegacyGenericKeyNotShared {
            provider: "microsoft",
            ..
        }
    ));

    let statuses = inspect_all_providers_with_lookup(|_| None, Some((env_path, &dotenv_map)));
    let ms_status = statuses.iter().find(|s| s.provider == "microsoft").unwrap();
    assert!(ms_status.configured);
    assert!(ms_status.region_configured);
    assert_eq!(ms_status.auth_header_name, "Ocp-Apim-Subscription-Key");
    let json_dump = serde_json::to_string(&statuses).unwrap();
    assert!(!json_dump.contains("gem-secret-001"));
    assert!(!json_dump.contains("ms-secret-002"));
}

/// [TC-AI-008] [Multi-Provider Auth Headers]
#[tokio::test]
async fn provider_specific_websocket_auth_headers_are_sent_per_provider() {
    for (provider, expected_header, expected_value) in [
        (AiProviderKind::GeminiLive, "x-goog-api-key", "gem-key-xyz"),
        (
            AiProviderKind::MicrosoftSpeech,
            "ocp-apim-subscription-key",
            "ms-key-abc",
        ),
        (
            AiProviderKind::OpenAiRealtime,
            "authorization",
            "Bearer oai-key-789",
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/ws", listener.local_addr().unwrap());
        let exp_hdr = expected_header.to_string();
        let exp_val = expected_value.to_string();

        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut got_val: Option<String> = None;
            let mut ws =
                tokio_tungstenite::accept_hdr_async(stream, |req: &Request, resp: Response| {
                    got_val = req
                        .headers()
                        .get(exp_hdr.as_str())
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                    Ok(resp)
                })
                .await
                .unwrap();
            assert_eq!(got_val.as_deref(), Some(exp_val.as_str()));
            let _setup = ws.next().await;
            let _ = ws
                .send(Message::Text(
                    json!({"setupComplete": {}}).to_string().into(),
                ))
                .await;
            tokio::time::sleep(Duration::from_millis(30)).await;
        });

        let raw_key = expected_value
            .strip_prefix("Bearer ")
            .unwrap_or(expected_value);
        let cfg = AiClientConfig {
            provider,
            ..AiClientConfig::local_mock(url, "en", EndpointingMode::AutomaticWithStreamEnd)
        };
        let mut client = AiLiveClient::connect(20, 1, Zeroizing::new(raw_key.to_string()), cfg)
            .await
            .expect("connect with provider auth header");
        let ev = client.recv_event().await.expect("setupComplete");
        assert!(matches!(ev, TranslatorEvent::SetupComplete { .. }));
        client.close_connection(20);
    }
}

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("{prefix}_{}_{seq}", std::process::id()));
        std::fs::create_dir_all(&path).expect("create temp test dir");
        Self(path)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// [TC-AI-022] [INV-7] [INV-9] [Security]
#[test]
fn endpoint_url_resolution_defaults_only_gemini_and_blocks_non_gemini_fallback() {
    let tmp = TempDirGuard::new("sonlo_ai_ep_default");
    let empty_env = tmp.0.join("empty.env");
    std::fs::write(&empty_env, "# no endpoint configured\n").expect("write empty dotenv");

    let gemini_url = resolve_provider_endpoint_url_with_lookup(
        AiProviderKind::GeminiLive,
        None,
        Some(&empty_env),
        |_| None,
    )
    .expect("GeminiLive must default to DEFAULT_LIVE_WS_URL when unset");
    assert_eq!(gemini_url, DEFAULT_LIVE_WS_URL);

    let gemini_blank = resolve_provider_endpoint_url_with_lookup(
        AiProviderKind::GeminiLive,
        Some("   \t "),
        Some(&empty_env),
        |_| None,
    )
    .expect("GeminiLive with blank explicit endpoint must default to DEFAULT_LIVE_WS_URL");
    assert_eq!(gemini_blank, DEFAULT_LIVE_WS_URL);

    for provider in [
        AiProviderKind::MicrosoftSpeech,
        AiProviderKind::OpenAiRealtime,
        AiProviderKind::CustomLiveWs,
    ] {
        let err =
            resolve_provider_endpoint_url_with_lookup(provider, None, Some(&empty_env), |_| None)
                .expect_err("non-Gemini provider must fail when endpoint URL is unset");
        match err {
            AiError::InvalidEndpoint(msg) => {
                assert!(
                    msg.contains(&format!(
                        "refusing to default provider '{}'",
                        provider.as_str()
                    )),
                    "expected refusal mentioning provider '{}', got: {msg}",
                    provider.as_str()
                );
                assert!(
                    msg.contains("Google Gemini"),
                    "expected refusal mentioning Google Gemini default endpoint, got: {msg}"
                );
            }
            other => panic!("expected AiError::InvalidEndpoint for {provider:?}, got {other:?}"),
        }
    }
}

/// [TC-AI-023] [INV-7] [Security]
#[test]
fn endpoint_url_resolution_enforces_wss_or_loopback_ws_and_trims_whitespace() {
    for (provider, input, expected) in [
        (
            AiProviderKind::OpenAiRealtime,
            "  wss://api.openai.com/v1/realtime?model=gpt-realtime  ",
            "wss://api.openai.com/v1/realtime?model=gpt-realtime",
        ),
        (
            AiProviderKind::MicrosoftSpeech,
            "\twss://eastus.stt.speech.microsoft.com/speech/universal/v2\n",
            "wss://eastus.stt.speech.microsoft.com/speech/universal/v2",
        ),
        (
            AiProviderKind::CustomLiveWs,
            "  ws://127.0.0.1:9000/ws  ",
            "ws://127.0.0.1:9000/ws",
        ),
        (
            AiProviderKind::CustomLiveWs,
            " ws://localhost:8080/live ",
            "ws://localhost:8080/live",
        ),
        (
            AiProviderKind::CustomLiveWs,
            "ws://LOCALHOST:8080/live",
            "ws://LOCALHOST:8080/live",
        ),
        (
            AiProviderKind::GeminiLive,
            "  ws://[::1]:9443/ws  ",
            "ws://[::1]:9443/ws",
        ),
    ] {
        let resolved = resolve_provider_endpoint_url(provider, Some(input), None)
            .expect("valid wss:// or loopback ws:// endpoint must succeed");
        assert_eq!(resolved, expected);
    }

    for cleartext_remote in [
        "ws://example.com/ws",
        "ws://192.168.1.50:8080/ws",
        "ws://127.0.0.2:8080/ws",
        "ws://127.0.0.1.evil.com/ws",
        "ws://localhost.evil.com/ws",
    ] {
        let err = resolve_provider_endpoint_url(
            AiProviderKind::OpenAiRealtime,
            Some(cleartext_remote),
            None,
        )
        .expect_err("non-loopback cleartext ws:// must be rejected");
        match err {
            AiError::InvalidEndpoint(msg) => {
                assert!(
                    msg.contains("refusing cleartext"),
                    "expected cleartext refusal for '{cleartext_remote}', got: {msg}"
                );
            }
            other => {
                panic!("expected InvalidEndpoint for '{cleartext_remote}', got {other:?}")
            }
        }
    }

    for bad_scheme in [
        "https://api.openai.com/v1/realtime",
        "http://localhost:8080/ws",
        "ftp://example.com/ws",
    ] {
        let err =
            resolve_provider_endpoint_url(AiProviderKind::MicrosoftSpeech, Some(bad_scheme), None)
                .expect_err("non-WebSocket scheme must be rejected");
        match err {
            AiError::InvalidEndpoint(msg) => {
                assert!(
                    msg.contains("unsupported endpoint scheme"),
                    "expected unsupported scheme error for '{bad_scheme}', got: {msg}"
                );
            }
            other => panic!("expected InvalidEndpoint for '{bad_scheme}', got {other:?}"),
        }
    }

    let userinfo_err = resolve_provider_endpoint_url(
        AiProviderKind::GeminiLive,
        Some("wss://user:pass@example.com/ws"),
        None,
    )
    .expect_err("credential-bearing endpoint URL must be rejected");
    match userinfo_err {
        AiError::InvalidEndpoint(msg) => {
            assert!(
                msg.contains("userinfo"),
                "expected userinfo rejection message, got: {msg}"
            );
        }
        other => panic!("expected InvalidEndpoint for userinfo URL, got {other:?}"),
    }

    let malformed_err =
        resolve_provider_endpoint_url(AiProviderKind::GeminiLive, Some("not-a-valid-url"), None)
            .expect_err("malformed endpoint URL must be rejected");
    assert!(
        matches!(malformed_err, AiError::InvalidUrl(_)),
        "expected InvalidUrl for malformed URL, got {malformed_err:?}"
    );
}

/// [TC-AI-024] [INV-7] [INV-9] [Credentials]
#[test]
fn endpoint_url_resolution_loads_dotenv_and_respects_precedence() {
    let tmp = TempDirGuard::new("sonlo_ai_ep_dotenv");
    let dotenv_path = tmp.0.join("provider.env");
    std::fs::write(
        &dotenv_path,
        "SONLO_AI_ENDPOINT_URL=\"  wss://dotenv.example.com/live  \"\n",
    )
    .expect("write dotenv");

    // 1. None explicit endpoint loads SONLO_AI_ENDPOINT_URL from .env
    let from_dotenv = resolve_provider_endpoint_url_with_lookup(
        AiProviderKind::OpenAiRealtime,
        None,
        Some(&dotenv_path),
        |_| None,
    )
    .expect("load SONLO_AI_ENDPOINT_URL from .env when explicit is None");
    assert_eq!(from_dotenv, "wss://dotenv.example.com/live");

    // 2. Blank explicit endpoint also falls back to .env
    let from_dotenv_blank = resolve_provider_endpoint_url_with_lookup(
        AiProviderKind::MicrosoftSpeech,
        Some("   "),
        Some(&dotenv_path),
        |_| None,
    )
    .expect("load SONLO_AI_ENDPOINT_URL from .env when explicit is blank");
    assert_eq!(from_dotenv_blank, "wss://dotenv.example.com/live");

    // 3. Process environment overrides .env
    let from_env = resolve_provider_endpoint_url_with_lookup(
        AiProviderKind::OpenAiRealtime,
        None,
        Some(&dotenv_path),
        |name| {
            (name == "SONLO_AI_ENDPOINT_URL")
                .then(|| "  wss://env-override.example.com/live  ".to_string())
        },
    )
    .expect("process env SONLO_AI_ENDPOINT_URL overrides .env");
    assert_eq!(from_env, "wss://env-override.example.com/live");

    // 4. Explicit endpoint overrides both process env and .env
    let from_explicit = resolve_provider_endpoint_url_with_lookup(
        AiProviderKind::OpenAiRealtime,
        Some("  wss://explicit.example.com/live  "),
        Some(&dotenv_path),
        |name| {
            (name == "SONLO_AI_ENDPOINT_URL")
                .then(|| "wss://env-override.example.com/live".to_string())
        },
    )
    .expect("explicit endpoint overrides env and .env");
    assert_eq!(from_explicit, "wss://explicit.example.com/live");

    // 5. Insecure cleartext endpoint loaded from .env is still rejected by URL policy
    let bad_dotenv_path = tmp.0.join("insecure.env");
    std::fs::write(
        &bad_dotenv_path,
        "SONLO_AI_ENDPOINT_URL=ws://remote.example.com/live\n",
    )
    .expect("write insecure dotenv");
    let bad_err = resolve_provider_endpoint_url_with_lookup(
        AiProviderKind::CustomLiveWs,
        None,
        Some(&bad_dotenv_path),
        |_| None,
    )
    .expect_err("insecure remote ws:// from .env must be rejected");
    match bad_err {
        AiError::InvalidEndpoint(msg) => {
            assert!(
                msg.contains("refusing cleartext"),
                "expected cleartext refusal for .env URL, got: {msg}"
            );
        }
        other => panic!("expected InvalidEndpoint for insecure .env URL, got {other:?}"),
    }
}
