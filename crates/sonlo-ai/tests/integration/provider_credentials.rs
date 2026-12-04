use std::path::Path;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::Message;
use zeroize::Zeroizing;

use sonlo_ai::client::{AiClientConfig, AiLiveClient, AiProviderKind};
use sonlo_ai::credentials::{
    inspect_all_providers_with_lookup, parse_dotenv_str, resolve_provider_api_key_with_lookup,
    CredentialError, CredentialSource,
};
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
