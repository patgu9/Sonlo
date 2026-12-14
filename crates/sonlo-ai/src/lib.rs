//! Sonlo AI live speech-translation WebSocket client and candidate lifecycle (`sonlo-ai`).

#![forbid(unsafe_code)]

pub mod candidate;
pub mod client;
pub mod credentials;
pub mod protocol;

pub use candidate::{CandidateAction, CandidateManager};
pub use client::{
    resolve_provider_endpoint_url, resolve_provider_endpoint_url_with_lookup, AiClientConfig,
    AiError, AiLiveClient, AiProviderKind, SourceLangDeliveryMode, DEFAULT_LIVE_WS_URL,
};
pub use credentials::{
    inspect_all_providers, inspect_all_providers_with_lookup, parse_dotenv_str,
    resolve_provider_api_key, resolve_provider_api_key_with_lookup, resolve_setting,
    CredentialError, CredentialSource, ProviderCredentialStatus, ResolvedApiKey,
    LEGACY_GENERIC_API_KEY_ENV,
};
pub use protocol::{
    build_live_prompt_system_instruction, build_live_prompt_system_instruction_with_terms,
    build_setup_message, build_setup_message_for_model, build_setup_message_from_request,
    build_setup_message_with_options, normalize_source_language_hint, render_live_prompt_template,
    GeminiVoice, LivePromptParams, SetupMessageRequest, SourceLanguageSetupOptions,
    TranslationPipeline, DEFAULT_LIVE_PROMPT_MODEL, DEFAULT_LIVE_PROMPT_TEMPLATE,
    DEFAULT_LIVE_TRANSLATE_MODEL,
};
