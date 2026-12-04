//! WebSocket client for Sonlo AI live bidirectional speech translation with heartbeat half-open
//! detection, entry-level stale-turn invalidation (TR20 Step 1), and usage accounting (TR1).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use thiserror::Error;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use url::Url;
use zeroize::Zeroizing;

use sonlo_core::traits::{EndpointingMode, RealtimeTranslator, TranslatorEvent};
use sonlo_core::types::SessionUsageMetrics;

use crate::protocol::{
    build_activity_end, build_activity_start, build_audio_stream_end, build_pcm16_audio_chunk,
    build_setup_message_with_options, parse_server_message, SourceLanguageSetupOptions,
    DEFAULT_LIVE_TRANSLATE_MODEL,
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
    #[error("invalid endpoint URL: {0}")]
    InvalidUrl(#[from] url::ParseError),
    #[error("invalid API key header value")]
    InvalidApiKeyHeader,
    #[error("websocket connection failed: {0}")]
    WebSocket(#[from] tokio_tungstenite::tungstenite::Error),
    #[error("setup handshake failed: {0}")]
    SetupRejected(String),
    #[error("setup handshake timed out")]
    SetupTimeout,
    #[error("client connection is closed")]
    Closed,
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

#[derive(Debug, Clone)]
pub struct AiClientConfig {
    pub provider: AiProviderKind,
    pub model: String,
    pub endpoint_url: String,
    pub target_language: String,
    /// Optional BCP-47 input language hint (e.g., `"zh-CN"`). `None` = auto-detect.
    pub source_language: Option<String>,
    pub endpointing_mode: EndpointingMode,
    pub enable_session_resumption: bool,
    pub resumption_handle: Option<String>,
    pub ping_interval: Duration,
    pub pong_timeout: Duration,
}

impl AiClientConfig {
    pub fn production(
        target_language: impl Into<String>,
        endpointing_mode: EndpointingMode,
    ) -> Self {
        Self {
            provider: AiProviderKind::default(),
            model: DEFAULT_LIVE_TRANSLATE_MODEL.to_string(),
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

    pub fn local_mock(
        endpoint_url: impl Into<String>,
        target_language: impl Into<String>,
        endpointing_mode: EndpointingMode,
    ) -> Self {
        Self {
            provider: AiProviderKind::CustomLiveWs,
            model: DEFAULT_LIVE_TRANSLATE_MODEL.to_string(),
            endpoint_url: endpoint_url.into(),
            target_language: target_language.into(),
            source_language: None,
            endpointing_mode,
            enable_session_resumption: false,
            resumption_handle: None,
            ping_interval: Duration::from_secs(5),
            pong_timeout: Duration::from_secs(3),
        }
    }
}

enum OutboundMsg {
    Text(String),
    Ping(Vec<u8>),
    Close,
}

/// Live WebSocket session bound to immutable `(conn_gen, lang_ver)`.
pub struct AiLiveClient {
    conn_gen: u64,
    endpointing_mode: EndpointingMode,
    tx_out: mpsc::Sender<OutboundMsg>,
    rx_events: Option<mpsc::Receiver<TranslatorEvent>>,
    active_turn_gen: Arc<AtomicU64>,
    min_valid_turn_gen: Arc<AtomicU64>,
    closed: Arc<AtomicBool>,
    usage: Arc<Mutex<SessionUsageMetrics>>,
}

impl AiLiveClient {
    /// Connects and waits for `SetupComplete`, automatically degrading optional source-language
    /// `setup` fields (`languageCodes` -> `systemInstruction` -> minimal) if the remote endpoint
    /// rejects an unsupported proto field with WebSocket close code `1007`.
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

        let attempts: Vec<(SourceLangDeliveryMode, bool, bool)> = if src.is_some() {
            vec![
                (
                    SourceLangDeliveryMode::LanguageCodesAndSystemInstruction,
                    true,
                    true,
                ),
                (SourceLangDeliveryMode::SystemInstructionOnly, false, true),
                (SourceLangDeliveryMode::MinimalAutoFallback, false, false),
            ]
        } else {
            vec![(SourceLangDeliveryMode::AutoDetect, false, false)]
        };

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
            )
            .await?;

            match tokio::time::timeout(setup_timeout, client.recv_event()).await {
                Ok(Some(TranslatorEvent::SetupComplete { .. })) => {
                    return Ok((client, *mode));
                }
                Ok(Some(TranslatorEvent::Disconnected { reason, .. })) => {
                    client.close_connection(conn_gen);
                    let is_invalid_payload = reason.contains("1007")
                        || reason.to_ascii_lowercase().contains("invalid")
                        || reason.to_ascii_lowercase().contains("unknown name")
                        || reason.to_ascii_lowercase().contains("not supported");
                    let has_more_attempts = idx + 1 < attempts.len();
                    if is_invalid_payload && has_more_attempts {
                        tracing::warn!(
                            conn_gen,
                            mode = mode.label(),
                            reason = %reason,
                            "remote rejected optional source-language setup field; retrying with narrower setup"
                        );
                        last_err = Some(AiError::SetupRejected(reason));
                        continue;
                    }
                    return Err(AiError::SetupRejected(reason));
                }
                Ok(other) => {
                    client.close_connection(conn_gen);
                    return Err(AiError::SetupRejected(format!(
                        "unexpected first event: {other:?}"
                    )));
                }
                Err(_) => {
                    client.close_connection(conn_gen);
                    return Err(AiError::SetupTimeout);
                }
            }
        }

        Err(last_err.unwrap_or(AiError::Closed))
    }

    /// Connects to the live AI endpoint with `x-goog-api-key` header (zeroized immediately after
    /// handshake construction), sends `setup`, and spawns reader + Ping/Pong heartbeat tasks.
    pub async fn connect(
        conn_gen: u64,
        lang_ver: u64,
        api_key: Zeroizing<String>,
        cfg: AiClientConfig,
    ) -> Result<Self, AiError> {
        let src = cfg.source_language.clone();
        let source_opts = SourceLanguageSetupOptions::full(src.as_deref());
        Self::connect_with_source_opts(conn_gen, lang_ver, api_key, cfg, source_opts).await
    }

    async fn connect_with_source_opts(
        conn_gen: u64,
        lang_ver: u64,
        api_key: Zeroizing<String>,
        cfg: AiClientConfig,
        source_opts: SourceLanguageSetupOptions<'_>,
    ) -> Result<Self, AiError> {
        static INIT_TLS_CRYPTO: std::sync::Once = std::sync::Once::new();
        INIT_TLS_CRYPTO.call_once(|| {
            #[allow(deprecated)]
            let _ = rustls::crypto::ring::default_provider().install_default();
        });

        let parsed = Url::parse(&cfg.endpoint_url)?;
        let mut req = parsed.as_str().into_client_request()?;
        cfg.provider
            .apply_auth_header(req.headers_mut(), api_key.as_str())?;
        // Zeroize API key immediately after constructing HTTP upgrade request
        drop(api_key);

        let (ws_stream, _resp) = tokio_tungstenite::connect_async(req).await?;
        let (mut ws_sink, mut ws_source) = ws_stream.split();

        let model_id = if cfg.model.trim().is_empty() {
            DEFAULT_LIVE_TRANSLATE_MODEL
        } else {
            cfg.model.as_str()
        };
        let setup_json = build_setup_message_with_options(
            model_id,
            &cfg.target_language,
            cfg.endpointing_mode,
            cfg.enable_session_resumption,
            cfg.resumption_handle.as_deref(),
            source_opts,
        );
        ws_sink
            .send(Message::Text(setup_json.to_string().into()))
            .await?;

        let (tx_out, mut rx_out) = mpsc::channel::<OutboundMsg>(256);
        let (tx_events, rx_events) = mpsc::channel::<TranslatorEvent>(256);

        let active_turn_gen = Arc::new(AtomicU64::new(1));
        let min_valid_turn_gen = Arc::new(AtomicU64::new(1));
        let closed = Arc::new(AtomicBool::new(false));
        let usage = Arc::new(Mutex::new(SessionUsageMetrics::new(conn_gen)));

        // Outbound writer task
        let closed_w = Arc::clone(&closed);
        tokio::spawn(async move {
            while let Some(msg) = rx_out.recv().await {
                let res = match msg {
                    OutboundMsg::Text(t) => ws_sink.send(Message::Text(t.into())).await,
                    OutboundMsg::Ping(p) => ws_sink.send(Message::Ping(p.into())).await,
                    OutboundMsg::Close => {
                        let _ = ws_sink.send(Message::Close(None)).await;
                        break;
                    }
                };
                if res.is_err() {
                    break;
                }
            }
            closed_w.store(true, Ordering::SeqCst);
        });

        // Inbound reader + Ping/Pong half-open connection watchdog task
        let tx_out_hb = tx_out.clone();
        let active_tg_r = Arc::clone(&active_turn_gen);
        let min_tg_r = Arc::clone(&min_valid_turn_gen);
        let closed_r = Arc::clone(&closed);
        let usage_r = Arc::clone(&usage);
        let ping_interval = cfg.ping_interval;
        let pong_timeout = cfg.pong_timeout;

        tokio::spawn(async move {
            let mut ping_tick = tokio::time::interval(ping_interval);
            // Skip immediate tick at t=0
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
                    () = pong_sleep => {
                        closed_r.store(true, Ordering::SeqCst);
                        let _ = tx_events.send(TranslatorEvent::Disconnected {
                            conn_gen,
                            reason: format!(
                                "heartbeat pong timeout after {} ms (half-open connection)",
                                pong_timeout.as_millis()
                            ),
                        }).await;
                        let _ = tx_out_hb.try_send(OutboundMsg::Close);
                        break;
                    }
                    _ = ping_tick.tick() => {
                        if awaiting_pong_deadline.is_none()
                            && tx_out_hb.try_send(OutboundMsg::Ping(b"sonlo".to_vec())).is_ok()
                        {
                            awaiting_pong_deadline = Some(tokio::time::Instant::now() + pong_timeout);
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
                                    &active_tg_r,
                                    &min_tg_r,
                                    &usage_r,
                                    &tx_events,
                                )
                                .await
                                {
                                    return;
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
                                            &active_tg_r,
                                            &min_tg_r,
                                            &usage_r,
                                            &tx_events,
                                        )
                                        .await
                                        {
                                            return;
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
                                    |f| format!("close code {}: {}", f.code, f.reason),
                                );
                                let _ = tx_events
                                    .send(TranslatorEvent::Disconnected { conn_gen, reason })
                                    .await;
                                break;
                            }
                            Some(Ok(Message::Frame(_))) => {}
                            Some(Err(err)) => {
                                closed_r.store(true, Ordering::SeqCst);
                                let _ = tx_events
                                    .send(TranslatorEvent::Disconnected {
                                        conn_gen,
                                        reason: err.to_string(),
                                    })
                                    .await;
                                break;
                            }
                            None => {
                                closed_r.store(true, Ordering::SeqCst);
                                let _ = tx_events
                                    .send(TranslatorEvent::Disconnected {
                                        conn_gen,
                                        reason: "websocket stream ended".into(),
                                    })
                                    .await;
                                break;
                            }
                        }
                    }
                }
            }
        });

        Ok(Self {
            conn_gen,
            endpointing_mode: cfg.endpointing_mode,
            tx_out,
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
        self.active_turn_gen.store(turn_gen, Ordering::SeqCst);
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
        if pcm_16k_mono.is_empty() {
            return Ok(());
        }
        if turn_gen < self.min_valid_turn_gen.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.active_turn_gen.store(turn_gen, Ordering::SeqCst);
        let payload = build_pcm16_audio_chunk(pcm_16k_mono);
        self.send_json(&payload).await?;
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
        if self.closed.load(Ordering::SeqCst) {
            return Err(AiError::Closed);
        }
        self.tx_out
            .send(OutboundMsg::Text(val.to_string()))
            .await
            .map_err(|_| AiError::Closed)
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
        let mut cur = self.min_valid_turn_gen.load(Ordering::SeqCst);
        while cur < target {
            match self.min_valid_turn_gen.compare_exchange(
                cur,
                target,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }
    }

    fn close_connection(&self, conn_gen: u64) {
        if conn_gen == self.conn_gen {
            self.closed.store(true, Ordering::SeqCst);
            let _ = self.tx_out.try_send(OutboundMsg::Close);
        }
    }
}

async fn handle_server_json(
    text: &str,
    conn_gen: u64,
    lang_ver: u64,
    active_tg_r: &Arc<AtomicU64>,
    min_tg_r: &Arc<AtomicU64>,
    usage_r: &Arc<Mutex<SessionUsageMetrics>>,
    tx_events: &mpsc::Sender<TranslatorEvent>,
) -> bool {
    let turn_gen = active_tg_r.load(Ordering::SeqCst);
    let min_valid = min_tg_r.load(Ordering::SeqCst);
    match parse_server_message(text, conn_gen, lang_ver, turn_gen) {
        Ok(events) => {
            for ev in events {
                // TR20 Step 1: drop stale turn audio/transcripts/turnComplete at entry!
                let is_stale = match &ev {
                    TranslatorEvent::ModelAudioPcm24k { turn_gen: tg, .. }
                    | TranslatorEvent::InputTranscription { turn_gen: tg, .. }
                    | TranslatorEvent::OutputTranscription { turn_gen: tg, .. }
                    | TranslatorEvent::TurnComplete { turn_gen: tg, .. } => *tg < min_valid,
                    _ => false,
                };
                if is_stale {
                    continue;
                }

                // Update per-connection audio & token accounting (TR1 / P0-3)
                match &ev {
                    TranslatorEvent::ModelAudioPcm24k { pcm_samples, .. } => {
                        if let Ok(mut m) = usage_r.lock() {
                            // 24 kHz mono -> samples / 24 = ms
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

                if tx_events.send(ev).await.is_err() {
                    return false;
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

    /// [TC-AI-011] [TR26]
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
}
