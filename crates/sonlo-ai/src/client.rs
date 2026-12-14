//! Live speech translation over WebSocket with heartbeat monitoring,
//! stale-turn filtering, and usage accounting.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use thiserror::Error;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use url::{Host, Url};
use zeroize::Zeroizing;

use sonlo_core::traits::{EndpointingMode, RealtimeTranslator, TranslatorEvent};
use sonlo_core::types::SessionUsageMetrics;

use crate::protocol::{
    build_activity_end, build_activity_start, build_audio_stream_end, build_pcm16_audio_chunk,
    build_setup_message_from_request, parse_server_message, SetupMessageRequest,
    SourceLanguageSetupOptions, TranslationPipeline,
};

pub const DEFAULT_LIVE_WS_URL: &str = "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";

/// Supported Live AI speech-translation provider backends.
///
/// Each provider owns an isolated API key namespace (`api_key_env_vars`) and authentication
/// header convention (`apply_auth_header`), preventing cross-provider key confusion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AiProviderKind {
    /// Default built-in provider: Google Gemini Live (`v1beta` `BidiGenerateContent`).
    #[default]
    GeminiLive,
    /// Microsoft Azure AI Speech / Live Translation provider.
    MicrosoftSpeech,
    /// `OpenAI` Realtime audio provider.
    OpenAiRealtime,
    /// Custom WebSocket endpoint speaking the compatible Live JSON protocol (e.g., proxy/mock).
    CustomLiveWs,
}

impl AiProviderKind {
    pub const ALL: &'static [Self] = &[
        Self::GeminiLive,
        Self::MicrosoftSpeech,
        Self::OpenAiRealtime,
        Self::CustomLiveWs,
    ];

    pub fn all() -> &'static [Self] {
        Self::ALL
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::GeminiLive => "gemini",
            Self::MicrosoftSpeech => "microsoft",
            Self::OpenAiRealtime => "openai",
            Self::CustomLiveWs => "custom",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::GeminiLive => "Google Gemini Live",
            Self::MicrosoftSpeech => "Microsoft Azure Speech",
            Self::OpenAiRealtime => "OpenAI Realtime",
            Self::CustomLiveWs => "Custom Live WebSocket",
        }
    }

    /// Strict provider parser returning an error for unrecognized provider names.
    pub fn parse(name: &str) -> Result<Self, AiError> {
        match name.trim().to_ascii_lowercase().as_str() {
            "gemini" | "gemini-live" | "google" | "google-gemini" => Ok(Self::GeminiLive),
            "microsoft" | "microsoft-speech" | "microsoft-live" | "azure" | "azure-speech"
            | "ms" => Ok(Self::MicrosoftSpeech),
            "openai" | "openai-realtime" => Ok(Self::OpenAiRealtime),
            "custom" | "custom-live-ws" | "custom-ws" => Ok(Self::CustomLiveWs),
            other => Err(AiError::UnsupportedProvider(other.to_string())),
        }
    }

    pub fn from_name(name: &str) -> Self {
        Self::parse(name).unwrap_or(Self::GeminiLive)
    }

    /// Provider-scoped API key environment variable lookup order (project-scoped first).
    pub fn api_key_env_vars(self) -> &'static [&'static str] {
        match self {
            Self::GeminiLive => &["SONLO_GEMINI_API_KEY", "GEMINI_API_KEY", "GOOGLE_API_KEY"],
            Self::MicrosoftSpeech => &[
                "SONLO_MICROSOFT_API_KEY",
                "MICROSOFT_API_KEY",
                "AZURE_SPEECH_KEY",
            ],
            Self::OpenAiRealtime => &["SONLO_OPENAI_API_KEY", "OPENAI_API_KEY"],
            Self::CustomLiveWs => &["SONLO_CUSTOM_API_KEY"],
        }
    }

    /// Optional region/endpoint-qualifier env vars used by providers that require a region.
    pub fn region_env_vars(self) -> &'static [&'static str] {
        match self {
            Self::MicrosoftSpeech => &[
                "SONLO_MICROSOFT_REGION",
                "MICROSOFT_REGION",
                "AZURE_SPEECH_REGION",
            ],
            Self::GeminiLive | Self::OpenAiRealtime | Self::CustomLiveWs => &[],
        }
    }

    /// HTTP header name used to authenticate WebSocket handshakes for this provider.
    pub fn auth_header_name(self) -> &'static str {
        match self {
            Self::GeminiLive | Self::CustomLiveWs => "x-goog-api-key",
            Self::MicrosoftSpeech => "Ocp-Apim-Subscription-Key",
            Self::OpenAiRealtime => "authorization",
        }
    }

    /// Inserts the provider-specific authentication header into a WebSocket upgrade request.
    pub fn apply_auth_header(
        self,
        headers: &mut tokio_tungstenite::tungstenite::http::HeaderMap,
        api_key: &str,
    ) -> Result<(), AiError> {
        let mut header_val = match self {
            Self::OpenAiRealtime => {
                let bearer = Zeroizing::new(format!("Bearer {api_key}"));
                HeaderValue::from_str(bearer.as_str()).map_err(|_| AiError::InvalidApiKeyHeader)?
            }
            Self::GeminiLive | Self::MicrosoftSpeech | Self::CustomLiveWs => {
                HeaderValue::from_str(api_key).map_err(|_| AiError::InvalidApiKeyHeader)?
            }
        };
        header_val.set_sensitive(true);
        let header_name =
            tokio_tungstenite::tungstenite::http::header::HeaderName::from_static(match self {
                Self::GeminiLive | Self::CustomLiveWs => "x-goog-api-key",
                Self::MicrosoftSpeech => "ocp-apim-subscription-key",
                Self::OpenAiRealtime => "authorization",
            });
        headers.insert(header_name, header_val);
        Ok(())
    }
}

#[derive(Debug, Error)]
pub enum AiError {
    #[error("unsupported AI provider '{0}' (expected one of: gemini, microsoft, openai, custom)")]
    UnsupportedProvider(String),
    #[error(
        "unsupported translation pipeline '{0}' (expected one of: live-prompt, live-translate)"
    )]
    UnsupportedPipeline(String),
    #[error("invalid endpoint URL: {0}")]
    InvalidUrl(#[from] url::ParseError),
    #[error("invalid endpoint URL policy: {0}")]
    InvalidEndpoint(String),
    #[error("invalid client configuration: {0}")]
    InvalidConfig(String),
    #[error("invalid API key header value")]
    InvalidApiKeyHeader,
    #[error("websocket connection failed: {0}")]
    WebSocket(#[from] tokio_tungstenite::tungstenite::Error),
    #[error("setup handshake failed: {0}")]
    SetupRejected(String),
    #[error("service unavailable during setup")]
    ServiceUnavailable,
    #[error("setup handshake timed out")]
    SetupTimeout,
    #[error("outbound websocket send timed out")]
    OutboundTimeout,
    #[error("client connection is closed")]
    Closed,
}

impl AiError {
    pub fn allows_initial_backup(&self) -> bool {
        use std::io::ErrorKind;
        use tokio_tungstenite::tungstenite::Error;
        match self {
            Self::SetupTimeout | Self::ServiceUnavailable => true,
            Self::WebSocket(Error::Http(response)) => {
                let body = response.body().as_deref().unwrap_or_default();
                let headers = response.headers();
                // Tungstenite only retains bytes read alongside the upgrade headers.
                matches!(response.status().as_u16(), 502..=504)
                    && !headers.contains_key("transfer-encoding")
                    && headers
                        .get_all("content-encoding")
                        .iter()
                        .all(|encoding| encoding.as_bytes().eq_ignore_ascii_case(b"identity"))
                    && headers.contains_key("content-length")
                    && headers.get_all("content-length").iter().all(|length| {
                        length.as_bytes().iter().all(u8::is_ascii_digit)
                            && length.to_str().ok().and_then(|s| s.parse().ok()) == Some(body.len())
                    })
                    && transient_http_body(body)
            }
            Self::WebSocket(Error::Io(error)) => matches!(
                error.kind(),
                ErrorKind::ConnectionRefused
                    | ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
                    | ErrorKind::HostUnreachable
                    | ErrorKind::NetworkUnreachable
                    | ErrorKind::TimedOut
            ),
            _ => false,
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum GatewayBody {
    Error { error: GatewayFailure },
    Direct(GatewayFailure),
    Code(u16),
    Message(String),
}

#[derive(serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum GatewayFailure {
    Fields {
        #[serde(default, deserialize_with = "present")]
        code: Option<u16>,
        #[serde(default, deserialize_with = "present")]
        status: Option<String>,
        #[serde(default, deserialize_with = "present")]
        message: Option<String>,
        #[serde(default, rename = "details")]
        _details: [(); 0],
        #[serde(default, rename = "errors")]
        _errors: [(); 0],
    },
}

fn present<'de, T: serde::Deserialize<'de>, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

fn transient_http_body(body: &[u8]) -> bool {
    if body.is_empty() {
        return true;
    }
    let Ok(text) = std::str::from_utf8(body) else {
        return false;
    };
    let GatewayFailure::Fields {
        code,
        status,
        message,
        ..
    } = match serde_json::from_str(text) {
        Ok(GatewayBody::Error { error } | GatewayBody::Direct(error)) => error,
        Ok(GatewayBody::Code(code)) => return matches!(code, 502..=504),
        Ok(GatewayBody::Message(message)) => return transient_http_text(&message),
        Err(_) => return transient_http_text(text),
    };
    (code.is_some() || status.is_some() || message.is_some())
        && matches!(code, None | Some(502..=504))
        && matches!(status.as_deref(), None | Some("UNAVAILABLE"))
        && message.as_deref().is_none_or(transient_http_text)
}

fn transient_http_text(text: &str) -> bool {
    let text = text.trim().to_ascii_lowercase();
    matches!(
        text.as_str(),
        "bad gateway"
            | "service unavailable"
            | "temporarily unavailable"
            | "service temporarily unavailable"
            | "unavailable"
            | "gateway timeout"
            | "gateway time-out"
            | "upstream request timeout"
            | "the service is currently unavailable."
    ) || text
        .strip_prefix("upstream ")
        .and_then(|rest| rest.strip_suffix(" timed out"))
        .is_some_and(|id| {
            !id.is_empty()
                && id.bytes().all(|byte| byte.is_ascii_digit())
                && !matches!(id.trim_start_matches('0'), "401" | "403" | "429")
        })
}

/// Reports which input-language hint strategy the remote Live endpoint accepted during `setup`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceLangDeliveryMode {
    /// No `source_language` requested; automatic language detection active.
    AutoDetect,
    /// Server accepted both `inputAudioTranscription.languageCodes` and `systemInstruction`.
    LanguageCodesAndSystemInstruction,
    /// Server rejected `languageCodes` (1007), accepted `systemInstruction` alone.
    SystemInstructionOnly,
    /// Server rejected optional hints (1007), fell back cleanly to minimal `setup`.
    MinimalAutoFallback,
}

impl SourceLangDeliveryMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::AutoDetect => "auto-detect",
            Self::LanguageCodesAndSystemInstruction => {
                "inputAudioTranscription.languageCodes + systemInstruction"
            }
            Self::SystemInstructionOnly => "systemInstruction (server rejected languageCodes)",
            Self::MinimalAutoFallback => "auto-detect fallback (server rejected setup hints)",
        }
    }
}

#[derive(Clone)]
pub struct AiClientConfig {
    pub voice_name: Option<crate::GeminiVoice>,
    pub pipeline: TranslationPipeline,
    pub system_prompt: Option<String>,
    pub terms_prompt: Option<String>,
    pub provider: AiProviderKind,
    pub model: String,
    pub endpoint_url: String,
    pub target_language: String,
    /// Optional BCP-47 input language hint (e.g., `"zh-CN"`). `None` = auto-detect.
    pub source_language: Option<String>,
    pub endpointing_mode: EndpointingMode,
    pub enable_session_resumption: bool,
    pub resumption_handle: Option<Zeroizing<String>>,
    pub ping_interval: Duration,
    pub pong_timeout: Duration,
}

fn redact_endpoint_url(raw: &str) -> String {
    match Url::parse(raw) {
        Ok(mut parsed) => {
            if !parsed.username().is_empty() || parsed.password().is_some() {
                let _ = parsed.set_username("");
                let _ = parsed.set_password(None);
            }
            let had_query = parsed.query().is_some();
            if had_query {
                parsed.set_query(None);
            }
            if parsed.fragment().is_some() {
                parsed.set_fragment(None);
            }
            if had_query {
                format!("{parsed}?<redacted>")
            } else {
                parsed.to_string()
            }
        }
        Err(_) => "<invalid-url>".to_string(),
    }
}

impl std::fmt::Debug for AiClientConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiClientConfig")
            .field("has_voice", &self.voice_name.is_some())
            .field("pipeline", &self.pipeline)
            .field(
                "system_prompt",
                &self.system_prompt.as_ref().map(|_| "<redacted>"),
            )
            .field(
                "terms_prompt",
                &self.terms_prompt.as_ref().map(|_| "<redacted>"),
            )
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("endpoint_url", &redact_endpoint_url(&self.endpoint_url))
            .field("target_language", &self.target_language)
            .field("source_language", &self.source_language)
            .field("endpointing_mode", &self.endpointing_mode)
            .field("enable_session_resumption", &self.enable_session_resumption)
            .field(
                "resumption_handle",
                &self.resumption_handle.as_ref().map(|_| "<redacted>"),
            )
            .field("ping_interval", &self.ping_interval)
            .field("pong_timeout", &self.pong_timeout)
            .finish()
    }
}

impl AiClientConfig {
    pub fn production(
        target_language: impl Into<String>,
        endpointing_mode: EndpointingMode,
    ) -> Self {
        Self::for_pipeline(
            TranslationPipeline::LiveTranslate,
            target_language,
            endpointing_mode,
        )
    }

    pub fn local_mock(
        endpoint_url: impl Into<String>,
        target_language: impl Into<String>,
        endpointing_mode: EndpointingMode,
    ) -> Self {
        Self::local_mock_for_pipeline(
            TranslationPipeline::LiveTranslate,
            endpoint_url,
            target_language,
            endpointing_mode,
        )
    }

    pub fn for_pipeline(
        pipeline: TranslationPipeline,
        target_language: impl Into<String>,
        endpointing_mode: EndpointingMode,
    ) -> Self {
        Self {
            provider: AiProviderKind::default(),
            voice_name: None,
            pipeline,
            system_prompt: None,
            terms_prompt: None,
            model: pipeline.default_model().to_string(),
            endpoint_url: DEFAULT_LIVE_WS_URL.to_string(),
            target_language: target_language.into(),
            source_language: None,
            endpointing_mode,
            enable_session_resumption: false,
            resumption_handle: None,
            ping_interval: Duration::from_secs(5),
            pong_timeout: Duration::from_secs(3),
        }
    }

    pub fn local_mock_for_pipeline(
        pipeline: TranslationPipeline,
        endpoint_url: impl Into<String>,
        target_language: impl Into<String>,
        endpointing_mode: EndpointingMode,
    ) -> Self {
        Self {
            provider: AiProviderKind::CustomLiveWs,
            endpoint_url: endpoint_url.into(),
            ..Self::for_pipeline(pipeline, target_language, endpointing_mode)
        }
    }
}

const OUTBOUND_SEND_TIMEOUT: Duration = Duration::from_secs(2);
const CLOSE_FRAME_TIMEOUT: Duration = Duration::from_millis(200);
const DISCONNECT_EVENT_TIMEOUT: Duration = Duration::from_millis(500);

enum CtrlMsg {
    Ping(Vec<u8>),
    Close,
}

#[derive(Default)]
pub struct NetworkTiming {
    pub sent: OnceLock<Instant>,
    pub received: OnceLock<Instant>,
}

type TurnObserver = OnceLock<(u64, Arc<NetworkTiming>)>;

enum OutboundMsg {
    Text(String, Option<u64>),
}

/// Resolves the WebSocket endpoint URL for `provider` without ever falling back to Google
/// Gemini's default endpoint for non-Gemini providers, and enforces `wss://` or loopback `ws://`.
pub fn resolve_provider_endpoint_url(
    provider: AiProviderKind,
    explicit_endpoint: Option<&str>,
    env_file: Option<&Path>,
) -> Result<String, AiError> {
    resolve_provider_endpoint_url_with_lookup(provider, explicit_endpoint, env_file, |name| {
        std::env::var(name).ok()
    })
}

/// Deterministic variant of [`resolve_provider_endpoint_url`] accepting a custom environment
/// lookup closure so callers and tests need not mutate process-global environment variables.
pub fn resolve_provider_endpoint_url_with_lookup<F>(
    provider: AiProviderKind,
    explicit_endpoint: Option<&str>,
    env_file: Option<&Path>,
    env_lookup: F,
) -> Result<String, AiError>
where
    F: FnMut(&str) -> Option<String>,
{
    let configured = explicit_endpoint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            crate::credentials::resolve_setting_with_lookup(
                "SONLO_AI_ENDPOINT_URL",
                env_file,
                env_lookup,
            )
        });

    let url = match configured {
        Some(url) => url,
        None if provider == AiProviderKind::GeminiLive => DEFAULT_LIVE_WS_URL.to_string(),
        None => {
            return Err(AiError::InvalidEndpoint(format!(
                "refusing to default provider '{}' to Google Gemini endpoint; pass an explicit endpoint URL or set SONLO_AI_ENDPOINT_URL",
                provider.as_str()
            )));
        }
    };

    validate_endpoint_url(&url)?;
    Ok(url)
}

fn validate_endpoint_url(raw: &str) -> Result<Url, AiError> {
    let parsed = Url::parse(raw)?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AiError::InvalidEndpoint(
            "endpoint URL must not contain userinfo credentials".into(),
        ));
    }
    match parsed.scheme() {
        "wss" => {
            if parsed.host().is_none() {
                return Err(AiError::InvalidEndpoint(
                    "endpoint URL must include a host".into(),
                ));
            }
        }
        "ws" => {
            let is_loopback = match parsed.host() {
                Some(Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
                Some(Host::Ipv4(ip)) => ip == std::net::Ipv4Addr::LOCALHOST,
                Some(Host::Ipv6(ip)) => ip == std::net::Ipv6Addr::LOCALHOST,
                None => false,
            };
            if !is_loopback {
                return Err(AiError::InvalidEndpoint(
                    "refusing cleartext ws:// for non-loopback host (only 127.0.0.1, ::1, and localhost are allowed)"
                        .into(),
                ));
            }
        }
        other => {
            return Err(AiError::InvalidEndpoint(format!(
                "unsupported endpoint scheme '{other}' (expected wss:// or loopback ws://)"
            )));
        }
    }
    Ok(parsed)
}

async fn wait_cancelled(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow_and_update() {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

async fn emit_disconnected(
    tx_events: &mpsc::Sender<TranslatorEvent>,
    cancel_rx: &mut watch::Receiver<bool>,
    conn_gen: u64,
    reason: String,
) {
    tokio::select! {
        biased;
        () = wait_cancelled(cancel_rx) => {}
        _ = tokio::time::timeout(
            DISCONNECT_EVENT_TIMEOUT,
            tx_events.send(TranslatorEvent::Disconnected { conn_gen, reason }),
        ) => {}
    }
}

/// Live WebSocket session bound to immutable `(conn_gen, lang_ver)`.
pub struct AiLiveClient {
    conn_gen: u64,
    endpointing_mode: EndpointingMode,
    observer: Arc<TurnObserver>,
    tx_out: mpsc::Sender<OutboundMsg>,
    tx_ctrl: mpsc::Sender<CtrlMsg>,
    cancel_tx: watch::Sender<bool>,
    rx_events: Option<mpsc::Receiver<TranslatorEvent>>,
    active_turn_gen: Arc<AtomicU64>,
    min_valid_turn_gen: Arc<AtomicU64>,
    closed: Arc<AtomicBool>,
    usage: Arc<Mutex<SessionUsageMetrics>>,
}

impl Drop for AiLiveClient {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
        let _ = self.tx_ctrl.try_send(CtrlMsg::Close);
        let _ = self.cancel_tx.send(true);
    }
}

impl AiLiveClient {
    /// Waits for setup, retrying unsupported source-language hints after a 1007 rejection.
    /// Only native translation can safely fall back to a setup without instructions.
    pub async fn connect_ready(
        conn_gen: u64,
        lang_ver: u64,
        api_key: Zeroizing<String>,
        cfg: AiClientConfig,
        setup_timeout: Duration,
    ) -> Result<(Self, SourceLangDeliveryMode), AiError> {
        let src = cfg
            .source_language
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let attempts = if src.is_some() {
            let mut modes = vec![
                (
                    SourceLangDeliveryMode::LanguageCodesAndSystemInstruction,
                    true,
                    true,
                ),
                (SourceLangDeliveryMode::SystemInstructionOnly, false, true),
            ];
            if cfg.pipeline == TranslationPipeline::LiveTranslate {
                modes.push((SourceLangDeliveryMode::MinimalAutoFallback, false, false));
            }
            modes
        } else {
            vec![(
                SourceLangDeliveryMode::AutoDetect,
                false,
                cfg.pipeline == TranslationPipeline::LivePrompt,
            )]
        };

        let deadline = tokio::time::Instant::now() + setup_timeout;
        let mut last_err: Option<AiError> = None;
        for (idx, (mode, use_lang_codes, use_sys_instr)) in attempts.iter().enumerate() {
            let source_opts = SourceLanguageSetupOptions {
                source_language_code: if *use_lang_codes || *use_sys_instr {
                    src.as_deref()
                } else {
                    None
                },
                include_transcription_language_codes: *use_lang_codes,
                include_system_instruction: *use_sys_instr,
            };

            let mut client = Self::connect_with_source_opts(
                conn_gen,
                lang_ver,
                Zeroizing::new(api_key.as_str().to_string()),
                cfg.clone(),
                source_opts,
                Some(deadline),
            )
            .await?;

            match tokio::time::timeout_at(deadline, client.recv_event()).await {
                Ok(Some(TranslatorEvent::SetupComplete { .. })) => {
                    return Ok((client, *mode));
                }
                Ok(Some(TranslatorEvent::Disconnected { reason, .. })) => {
                    client.close_connection(conn_gen);
                    if reason == crate::protocol::SERVICE_UNAVAILABLE {
                        return Err(AiError::ServiceUnavailable);
                    }
                    let is_invalid_payload = reason == "close code 1007";
                    let has_more_attempts = idx + 1 < attempts.len();
                    if is_invalid_payload && has_more_attempts {
                        tracing::warn!(
                            conn_gen,
                            mode = mode.label(),
                            "remote rejected optional source-language setup field; retrying with narrower setup"
                        );
                        last_err = Some(AiError::SetupRejected(reason));
                        continue;
                    }
                    return Err(AiError::SetupRejected(reason));
                }
                Ok(_) => {
                    client.close_connection(conn_gen);
                    return Err(AiError::SetupRejected("unexpected first event".into()));
                }
                Err(_) => {
                    client.close_connection(conn_gen);
                    return Err(AiError::SetupTimeout);
                }
            }
        }

        Err(last_err.unwrap_or(AiError::Closed))
    }

    /// Builds the upgrade request with the provider’s authentication header, drops the
    /// zeroizing key buffer, sends `setup`, and starts the reader, writer, and heartbeat.
    pub async fn connect(
        conn_gen: u64,
        lang_ver: u64,
        api_key: Zeroizing<String>,
        cfg: AiClientConfig,
    ) -> Result<Self, AiError> {
        let src = cfg.source_language.clone();
        let source_opts = SourceLanguageSetupOptions::full(src.as_deref());
        Self::connect_with_source_opts(conn_gen, lang_ver, api_key, cfg, source_opts, None).await
    }

    async fn connect_with_source_opts(
        conn_gen: u64,
        lang_ver: u64,
        api_key: Zeroizing<String>,
        cfg: AiClientConfig,
        source_opts: SourceLanguageSetupOptions<'_>,
        deadline: Option<tokio::time::Instant>,
    ) -> Result<Self, AiError> {
        static INIT_TLS_CRYPTO: std::sync::Once = std::sync::Once::new();
        if cfg.ping_interval.is_zero() || cfg.pong_timeout.is_zero() {
            return Err(AiError::InvalidConfig(
                "ping_interval and pong_timeout must be greater than zero".into(),
            ));
        }

        INIT_TLS_CRYPTO.call_once(|| {
            #[allow(deprecated)]
            let _ = rustls::crypto::ring::default_provider().install_default();
        });

        let parsed = validate_endpoint_url(&cfg.endpoint_url)?;
        let mut req = parsed.as_str().into_client_request()?;
        cfg.provider
            .apply_auth_header(req.headers_mut(), api_key.as_str())?;
        drop(api_key);

        let (ws_stream, _resp) = match deadline {
            Some(dl) => tokio::time::timeout_at(dl, tokio_tungstenite::connect_async(req))
                .await
                .map_err(|_| AiError::SetupTimeout)??,
            None => tokio_tungstenite::connect_async(req).await?,
        };
        let (mut ws_sink, mut ws_source) = ws_stream.split();

        let model_id = if cfg.model.trim().is_empty() {
            cfg.pipeline.default_model()
        } else {
            cfg.model.as_str()
        };
        let setup_json = build_setup_message_from_request(&SetupMessageRequest {
            voice_name: cfg.voice_name.as_ref(),
            pipeline: cfg.pipeline,
            model_id,
            target_language_code: &cfg.target_language,
            endpointing_mode: cfg.endpointing_mode,
            enable_session_resumption: cfg.enable_session_resumption,
            resumption_handle: cfg.resumption_handle.as_deref().map(String::as_str),
            source_opts,
            custom_system_instruction: cfg.system_prompt.as_deref(),
            terms_prompt: cfg.terms_prompt.as_deref(),
        });
        let setup_frame = Message::Text(setup_json.to_string().into());
        match deadline {
            Some(dl) => tokio::time::timeout_at(dl, ws_sink.send(setup_frame))
                .await
                .map_err(|_| AiError::SetupTimeout)??,
            None => ws_sink.send(setup_frame).await?,
        }

        let (tx_out, mut rx_out) = mpsc::channel::<OutboundMsg>(256);
        let (tx_ctrl, mut rx_ctrl) = mpsc::channel::<CtrlMsg>(16);
        let (cancel_tx, mut cancel_rx_w) = watch::channel(false);
        let mut cancel_rx_r = cancel_tx.subscribe();
        let (tx_events, rx_events) = mpsc::channel::<TranslatorEvent>(256);

        let active_turn_gen = Arc::new(AtomicU64::new(1));
        let min_valid_turn_gen = Arc::new(AtomicU64::new(1));
        let closed = Arc::new(AtomicBool::new(false));
        let usage = Arc::new(Mutex::new(SessionUsageMetrics::new(conn_gen)));

        let observer = Arc::new(TurnObserver::new());
        let observer_w = Arc::clone(&observer);
        let observer_r = Arc::clone(&observer);
        let min_tg_w = Arc::clone(&min_valid_turn_gen);
        let closed_w = Arc::clone(&closed);
        tokio::spawn(async move {
            let mut send_close_frame = false;
            loop {
                tokio::select! {
                    biased;
                    () = wait_cancelled(&mut cancel_rx_w) => {
                        send_close_frame = true;
                        break;
                    }
                    maybe_ctrl = rx_ctrl.recv() => {
                        match maybe_ctrl {
                            Some(CtrlMsg::Ping(p)) => {
                                let send_res = tokio::select! {
                                    biased;
                                    () = wait_cancelled(&mut cancel_rx_w) => {
                                        send_close_frame = true;
                                        break;
                                    }
                                    res = ws_sink.send(Message::Ping(p.into())) => res,
                                };
                                if send_res.is_err() {
                                    break;
                                }
                            }
                            Some(CtrlMsg::Close) | None => {
                                send_close_frame = true;
                                break;
                            }
                        }
                    }
                    maybe_out = rx_out.recv() => {
                        match maybe_out {
                            Some(OutboundMsg::Text(t, speech)) => {
                                let send_res = tokio::select! {
                                    biased;
                                    () = wait_cancelled(&mut cancel_rx_w) => {
                                        send_close_frame = true;
                                        break;
                                    }
                                    res = ws_sink.send(Message::Text(t.into())) => res,
                                };
                                if send_res.is_err() {
                                    break;
                                }
                                if let Some((tg, timing)) = observer_w.get() {
                                    if speech == Some(*tg) && *tg >= min_tg_w.load(Ordering::SeqCst) {
                                        timing.sent.get_or_init(Instant::now);
                                    }
                                }
                            }
                            None => {
                                send_close_frame = true;
                                break;
                            }
                        }
                    }
                }
            }
            if send_close_frame {
                let _ =
                    tokio::time::timeout(CLOSE_FRAME_TIMEOUT, ws_sink.send(Message::Close(None)))
                        .await;
            }
            closed_w.store(true, Ordering::SeqCst);
        });

        let tx_ctrl_hb = tx_ctrl.clone();
        let reader_shutdown_tx = cancel_tx.clone();
        let active_tg_r = Arc::clone(&active_turn_gen);
        let min_tg_r = Arc::clone(&min_valid_turn_gen);
        let closed_r = Arc::clone(&closed);
        let usage_r = Arc::clone(&usage);
        let ping_interval = cfg.ping_interval;
        let pong_timeout = cfg.pong_timeout;

        tokio::spawn(async move {
            let mut ping_tick = tokio::time::interval(ping_interval);
            ping_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            // Consume Tokio’s immediate first tick so the first ping waits a full interval.
            ping_tick.tick().await;
            let mut awaiting_pong_deadline: Option<tokio::time::Instant> = None;

            loop {
                let pong_sleep = async {
                    if let Some(deadline) = awaiting_pong_deadline {
                        tokio::time::sleep_until(deadline).await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                };

                tokio::select! {
                    biased;
                    () = wait_cancelled(&mut cancel_rx_r) => {
                        break;
                    }
                    () = tx_events.closed() => {
                        break;
                    }
                    () = pong_sleep => {
                        closed_r.store(true, Ordering::SeqCst);
                        emit_disconnected(
                            &tx_events,
                            &mut cancel_rx_r,
                            conn_gen,
                            format!(
                                "heartbeat pong timeout after {} ms (half-open connection)",
                                pong_timeout.as_millis()
                            ),
                        )
                        .await;
                        let _ = tx_ctrl_hb.try_send(CtrlMsg::Close);
                        break;
                    }
                    _ = ping_tick.tick() => {
                        if awaiting_pong_deadline.is_none() {
                            match tx_ctrl_hb.try_send(CtrlMsg::Ping(b"sonlo".to_vec())) {
                                Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => {
                                    // Even if control queue is full due to a stalled writer,
                                    // arm the pong deadline so half-open detection still fires.
                                    awaiting_pong_deadline =
                                        Some(tokio::time::Instant::now() + pong_timeout);
                                }
                                Err(mpsc::error::TrySendError::Closed(_)) => {
                                    closed_r.store(true, Ordering::SeqCst);
                                    emit_disconnected(
                                        &tx_events,
                                        &mut cancel_rx_r,
                                        conn_gen,
                                        "outbound writer task closed during heartbeat".into(),
                                    )
                                    .await;
                                    break;
                                }
                            }
                        }
                    }
                    maybe_frame = ws_source.next() => {
                        match maybe_frame {
                            Some(Ok(Message::Text(text))) => {
                                awaiting_pong_deadline = None;
                                if !handle_server_json(
                                    text.as_str(),
                                    conn_gen,
                                    lang_ver,
                                    (&active_tg_r, &observer_r),
                                    &min_tg_r,
                                    &usage_r,
                                    &tx_events,
                                    &mut cancel_rx_r,
                                )
                                .await
                                {
                                    break;
                                }
                            }
                            Some(Ok(Message::Binary(bin))) => {
                                // Live endpoints often deliver JSON UTF-8 inside binary WebSocket frames.
                                awaiting_pong_deadline = None;
                                match std::str::from_utf8(&bin) {
                                    Ok(text) => {
                                        if !handle_server_json(
                                            text,
                                            conn_gen,
                                            lang_ver,
                                            (&active_tg_r, &observer_r),
                                            &min_tg_r,
                                            &usage_r,
                                            &tx_events,
                                            &mut cancel_rx_r,
                                        )
                                        .await
                                        {
                                            break;
                                        }
                                    }
                                    Err(err) => {
                                        tracing::warn!(conn_gen, error = %err, "received non-UTF8 binary frame");
                                    }
                                }
                            }
                            Some(Ok(Message::Pong(_))) => {
                                awaiting_pong_deadline = None;
                            }
                            Some(Ok(Message::Ping(_))) => {
                                // tungstenite replies to Ping automatically; treat as liveness
                                awaiting_pong_deadline = None;
                            }
                            Some(Ok(Message::Close(frame))) => {
                                closed_r.store(true, Ordering::SeqCst);
                                let reason = frame.map_or_else(
                                    || "remote closed".into(),
                                    |f| format!("close code {}", u16::from(f.code)),
                                );
                                emit_disconnected(&tx_events, &mut cancel_rx_r, conn_gen, reason)
                                    .await;
                                break;
                            }
                            Some(Ok(Message::Frame(_))) => {}
                            Some(Err(err)) => {
                                closed_r.store(true, Ordering::SeqCst);
                                emit_disconnected(
                                    &tx_events,
                                    &mut cancel_rx_r,
                                    conn_gen,
                                    err.to_string(),
                                )
                                .await;
                                break;
                            }
                            None => {
                                closed_r.store(true, Ordering::SeqCst);
                                emit_disconnected(
                                    &tx_events,
                                    &mut cancel_rx_r,
                                    conn_gen,
                                    "websocket stream ended".into(),
                                )
                                .await;
                                break;
                            }
                        }
                    }
                }
            }

            closed_r.store(true, Ordering::SeqCst);
            let _ = reader_shutdown_tx.send(true);
        });

        Ok(Self {
            conn_gen,
            endpointing_mode: cfg.endpointing_mode,
            observer,
            tx_out,
            tx_ctrl,
            cancel_tx,
            rx_events: Some(rx_events),
            active_turn_gen,
            min_valid_turn_gen,
            closed,
            usage,
        })
    }

    pub fn conn_gen(&self) -> u64 {
        self.conn_gen
    }

    pub fn usage_metrics(&self) -> SessionUsageMetrics {
        self.usage.lock().map(|g| g.clone()).unwrap_or_default()
    }

    /// Starts a new speaking turn (sends `activityStart` in `ManualActivity` mode).
    pub async fn start_turn(&self, turn_gen: u64) -> Result<(), AiError> {
        if turn_gen < self.min_valid_turn_gen.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.active_turn_gen.fetch_max(turn_gen, Ordering::SeqCst);
        if self.endpointing_mode == EndpointingMode::ManualActivity {
            self.send_json(&build_activity_start()).await?;
        }
        Ok(())
    }

    /// Sends a 16 kHz mono PCM16 audio chunk for `turn_gen` and updates uplink ms accounting.
    pub async fn send_pcm16_chunk(
        &self,
        turn_gen: u64,
        pcm_16k_mono: &[i16],
    ) -> Result<(), AiError> {
        self.send_speech(turn_gen, pcm_16k_mono, None).await
    }

    /// The runtime assigns one speaking turn per connection. Silent taps never bind it.
    pub async fn send_speech(
        &self,
        turn_gen: u64,
        pcm_16k_mono: &[i16],
        timing: Option<&Arc<NetworkTiming>>,
    ) -> Result<(), AiError> {
        if pcm_16k_mono.is_empty() {
            return Ok(());
        }
        if turn_gen < self.min_valid_turn_gen.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.active_turn_gen.fetch_max(turn_gen, Ordering::SeqCst);
        let payload = build_pcm16_audio_chunk(pcm_16k_mono);
        let speech = timing.map(|slots| {
            self.observer.get_or_init(|| (turn_gen, Arc::clone(slots)));
            turn_gen
        });
        self.enqueue_json(&payload, speech).await?;
        if let Ok(mut m) = self.usage.lock() {
            m.uplink_pcm_ms += (pcm_16k_mono.len() as u64 * 1000) / 16_000;
        }
        Ok(())
    }

    /// Ends the current turn using the configured endpointing strategy (`activityEnd` vs `audioStreamEnd`).
    pub async fn end_turn(&self, turn_gen: u64) -> Result<(), AiError> {
        if turn_gen < self.min_valid_turn_gen.load(Ordering::SeqCst) {
            return Ok(());
        }
        let msg = match self.endpointing_mode {
            EndpointingMode::ManualActivity => build_activity_end(),
            EndpointingMode::AutomaticWithStreamEnd => build_audio_stream_end(),
        };
        self.send_json(&msg).await
    }

    pub async fn recv_event(&mut self) -> Option<TranslatorEvent> {
        match self.rx_events.as_mut() {
            Some(rx) => rx.recv().await,
            None => None,
        }
    }

    /// Takes ownership of the inbound event receiver so callers can multiplex events across
    /// concurrent turn connections while retaining `&AiLiveClient` for audio sending & metrics.
    pub fn take_event_receiver(&mut self) -> Option<mpsc::Receiver<TranslatorEvent>> {
        self.rx_events.take()
    }

    async fn send_json(&self, val: &serde_json::Value) -> Result<(), AiError> {
        self.enqueue_json(val, None).await
    }

    async fn enqueue_json(
        &self,
        val: &serde_json::Value,
        speech: Option<u64>,
    ) -> Result<(), AiError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(AiError::Closed);
        }
        match tokio::time::timeout(
            OUTBOUND_SEND_TIMEOUT,
            self.tx_out.send(OutboundMsg::Text(val.to_string(), speech)),
        )
        .await
        {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(AiError::Closed),
            Err(_) => Err(AiError::OutboundTimeout),
        }
    }
}

impl RealtimeTranslator for AiLiveClient {
    fn endpointing_mode(&self) -> EndpointingMode {
        self.endpointing_mode
    }

    fn invalidate_turn(&self, conn_gen: u64, old_turn_gen: u64) {
        if conn_gen != self.conn_gen {
            return;
        }
        let target = old_turn_gen.saturating_add(1);
        self.min_valid_turn_gen.fetch_max(target, Ordering::SeqCst);
    }

    fn close_connection(&self, conn_gen: u64) {
        if conn_gen == self.conn_gen {
            self.closed.store(true, Ordering::SeqCst);
            let _ = self.tx_ctrl.try_send(CtrlMsg::Close);
            let _ = self.cancel_tx.send(true);
        }
    }
}

fn is_stale_turn_event(ev: &TranslatorEvent, min_valid: u64) -> bool {
    match ev {
        TranslatorEvent::ModelAudioPcm24k { turn_gen: tg, .. }
        | TranslatorEvent::InputTranscription { turn_gen: tg, .. }
        | TranslatorEvent::OutputTranscription { turn_gen: tg, .. }
        | TranslatorEvent::TurnComplete { turn_gen: tg, .. } => *tg < min_valid,
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_server_json(
    text: &str,
    conn_gen: u64,
    lang_ver: u64,
    (active_tg_r, observer): (&AtomicU64, &TurnObserver),
    min_tg_r: &Arc<AtomicU64>,
    usage_r: &Arc<Mutex<SessionUsageMetrics>>,
    tx_events: &mpsc::Sender<TranslatorEvent>,
    cancel_rx: &mut watch::Receiver<bool>,
) -> bool {
    let turn_gen = active_tg_r.load(Ordering::SeqCst);
    match parse_server_message(text, conn_gen, lang_ver, turn_gen) {
        Ok(events) => {
            for ev in events {
                // A new turn can invalidate events from the same server message between iterations.
                if is_stale_turn_event(&ev, min_tg_r.load(Ordering::SeqCst)) {
                    continue;
                }

                match &ev {
                    TranslatorEvent::ModelAudioPcm24k { pcm_samples, .. } => {
                        if let Some((tg, timing)) = observer.get() {
                            if *tg == turn_gen && !pcm_samples.is_empty() {
                                timing.received.get_or_init(Instant::now);
                            }
                        }
                        if let Ok(mut m) = usage_r.lock() {
                            m.downlink_pcm_ms += (pcm_samples.len() as u64 * 1000) / 24_000;
                        }
                    }
                    TranslatorEvent::UsageMetadata {
                        prompt_details,
                        response_details,
                        total_tokens,
                        ..
                    } => {
                        if let Ok(mut m) = usage_r.lock() {
                            m.record_usage_report(prompt_details, response_details, *total_tokens);
                        }
                    }
                    _ => {}
                }

                // The turn may have been invalidated while waiting for the usage lock.
                if is_stale_turn_event(&ev, min_tg_r.load(Ordering::SeqCst)) {
                    continue;
                }

                tokio::select! {
                    biased;
                    () = wait_cancelled(cancel_rx) => return false,
                    res = tx_events.send(ev) => {
                        if res.is_err() {
                            return false;
                        }
                    }
                }
            }
        }
        Err(err) => {
            tracing::warn!(conn_gen, error = %err, "failed to parse server JSON message");
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [TC-AI-010] [Security]
    #[test]
    fn provider_auth_header_rejects_invalid_control_characters() {
        let mut headers = tokio_tungstenite::tungstenite::http::HeaderMap::new();
        let err = AiProviderKind::GeminiLive
            .apply_auth_header(&mut headers, "bad-key\r\nInjected: true")
            .expect_err("CRLF in API key must fail header validation");
        assert!(matches!(err, AiError::InvalidApiKeyHeader));
        assert!(headers.is_empty());
    }

    /// [TC-AI-011]
    #[test]
    fn provider_auth_header_marks_value_sensitive_across_all_providers() {
        for provider in [
            AiProviderKind::GeminiLive,
            AiProviderKind::MicrosoftSpeech,
            AiProviderKind::OpenAiRealtime,
            AiProviderKind::CustomLiveWs,
        ] {
            let mut headers = tokio_tungstenite::tungstenite::http::HeaderMap::new();
            provider
                .apply_auth_header(&mut headers, "sk-secret-provider-key-999")
                .expect("valid key inserts header");
            let val = headers
                .get(provider.auth_header_name())
                .expect("auth header present");
            assert!(
                val.is_sensitive(),
                "auth header must be marked sensitive for {provider:?}"
            );
            let dbg = format!("{headers:?}");
            assert!(
                !dbg.contains("sk-secret-provider-key-999"),
                "HeaderMap Debug leaked key: {dbg}"
            );
        }
    }

    /// [TC-AI-015] [Security]
    #[test]
    fn client_config_debug_redacts_resumption_handle_and_url_secrets() {
        let cfg = AiClientConfig {
            endpoint_url: "wss://alice:super-secret-pw@api.example.com/ws?key=AIzaSecretQuery#frag"
                .into(),
            enable_session_resumption: true,
            resumption_handle: Some(Zeroizing::new("secret-resumption-handle-42".into())),
            ..AiClientConfig::production("en", EndpointingMode::AutomaticWithStreamEnd)
        };
        let dbg = format!("{cfg:?}");
        for secret in [
            "alice",
            "super-secret-pw",
            "AIzaSecretQuery",
            "frag",
            "secret-resumption-handle-42",
        ] {
            assert!(
                !dbg.contains(secret),
                "AiClientConfig Debug leaked secret '{secret}': {dbg}"
            );
        }
        assert!(dbg.contains("<redacted>"));
        assert!(dbg.contains("wss://api.example.com/ws?<redacted>"));

        let invalid_cfg = AiClientConfig {
            endpoint_url: "not a url?key=LEAK_ME".into(),
            ..AiClientConfig::production("en", EndpointingMode::AutomaticWithStreamEnd)
        };
        let invalid_dbg = format!("{invalid_cfg:?}");
        assert!(!invalid_dbg.contains("LEAK_ME"));
        assert!(invalid_dbg.contains("<invalid-url>"));
    }

    /// [TC-AI-016] [Security]
    #[test]
    fn endpoint_url_policy_rejects_userinfo_and_non_loopback_cleartext() {
        assert!(validate_endpoint_url(DEFAULT_LIVE_WS_URL).is_ok());
        assert!(validate_endpoint_url("ws://127.0.0.1:9000/ws").is_ok());
        assert!(validate_endpoint_url("ws://[::1]:9000/ws").is_ok());
        assert!(validate_endpoint_url("ws://localhost:9000/ws").is_ok());
        assert!(validate_endpoint_url("ws://LOCALHOST:9000/ws").is_ok());

        for bad_url in [
            "ws://example.com/ws",
            "ws://192.168.1.10:8080/ws",
            "ws://127.0.0.2:8080/ws",
            "http://localhost:8080/ws",
            "https://example.com/ws",
            "wss://user:pass@example.com/ws",
            "wss://user@example.com/ws",
            "wss://:pass@example.com/ws",
            "ws://user@127.0.0.1:8080/ws",
        ] {
            let err = validate_endpoint_url(bad_url)
                .expect_err(&format!("URL '{bad_url}' must be rejected by policy"));
            assert!(
                matches!(err, AiError::InvalidEndpoint(_)),
                "expected InvalidEndpoint for '{bad_url}', got {err:?}"
            );
        }
    }

    /// [TC-AI-017] [Reliability]
    #[tokio::test]
    async fn zero_heartbeat_durations_rejected_before_connect() {
        let zero_interval_cfg = AiClientConfig {
            ping_interval: Duration::ZERO,
            ..AiClientConfig::local_mock(
                "ws://127.0.0.1:1/ws",
                "en",
                EndpointingMode::AutomaticWithStreamEnd,
            )
        };
        let err1 = AiLiveClient::connect(1, 1, Zeroizing::new("k".into()), zero_interval_cfg)
            .await
            .err()
            .expect("zero ping_interval must fail");
        assert!(matches!(err1, AiError::InvalidConfig(_)));

        let zero_timeout_cfg = AiClientConfig {
            pong_timeout: Duration::ZERO,
            ..AiClientConfig::local_mock(
                "ws://127.0.0.1:1/ws",
                "en",
                EndpointingMode::AutomaticWithStreamEnd,
            )
        };
        let err2 = AiLiveClient::connect(1, 1, Zeroizing::new("k".into()), zero_timeout_cfg)
            .await
            .err()
            .expect("zero pong_timeout must fail");
        assert!(matches!(err2, AiError::InvalidConfig(_)));
    }
}
