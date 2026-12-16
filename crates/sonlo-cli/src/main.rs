//! Command-line probes, device inspection, and interactive push-to-talk sessions.

mod mock_server;
mod probes;
mod ptt;
mod terminal;

use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::{Args, Parser, Subcommand};
use sonlo_ai::{resolve_setting, TranslationPipeline};
use sonlo_audio::capture::{AecConfig, AecDuckingLevel, AecMode};

#[derive(Parser)]
#[command(
    name = "sonlo-cli",
    version,
    about = "Sonlo Phase 0 Risk Probes (P0-1, P0-2, P0-3, P0-5, P0-6)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Args)]
struct TranslationArgs {
    /// Translator pipeline (honors `SONLO_AI_PIPELINE`, defaults to live-prompt).
    #[arg(long, value_name = "live-prompt|live-translate")]
    pipeline: Option<String>,
    /// Live AI model identifier (honors `SONLO_AI_MODEL`).
    #[arg(long)]
    model: Option<String>,
    /// Override the live-prompt interpreter instructions (honors `SONLO_AI_SYSTEM_PROMPT`).
    #[arg(long, value_name = "TEXT")]
    system_prompt: Option<String>,
    /// Terminology for the live-prompt interpreter (honors `SONLO_AI_TERMS_PROMPT`).
    #[arg(long, value_name = "TEXT")]
    terms_prompt: Option<String>,
}

struct TranslationOptions {
    pipeline: TranslationPipeline,
    model_id: String,
    system_prompt: Option<String>,
    terms_prompt: Option<String>,
}

impl TranslationArgs {
    fn resolve(self, env_file: Option<&Path>) -> Result<TranslationOptions> {
        let pipeline = self
            .pipeline
            .or_else(|| resolve_setting("SONLO_AI_PIPELINE", env_file))
            .as_deref()
            .map(TranslationPipeline::parse)
            .transpose()?
            .unwrap_or_default();
        let model_id = self
            .model
            .filter(|model| !model.trim().is_empty())
            .or_else(|| resolve_setting("SONLO_AI_MODEL", env_file))
            .unwrap_or_else(|| pipeline.default_model().to_string());
        let system_prompt = self
            .system_prompt
            .or_else(|| resolve_setting("SONLO_AI_SYSTEM_PROMPT", env_file));
        Ok(TranslationOptions {
            pipeline,
            model_id,
            system_prompt,
            terms_prompt: self
                .terms_prompt
                .or_else(|| resolve_setting("SONLO_AI_TERMS_PROMPT", env_file)),
        })
    }
}

#[derive(Subcommand)]
enum Commands {
    /// Endpointing mode comparison (activityStart/End vs audioStreamEnd), voiceprint & echo.
    #[command(name = "p0-1")]
    P01 {
        #[command(flatten)]
        translation: TranslationArgs,
        /// Live AI provider identifier ("gemini", "microsoft", "openai", "custom"; honors `SONLO_AI_PROVIDER`).
        #[arg(long)]
        provider: Option<String>,
        #[arg(long, default_value = "en")]
        target_lang: String,
        #[arg(long)]
        wav_in: Option<PathBuf>,
        #[arg(long)]
        wav_out: Option<PathBuf>,
        #[arg(long)]
        api_key_file: Option<PathBuf>,
        /// Optional path to a `.env` file with provider-scoped API keys (default: ./.env).
        #[arg(long)]
        env_file: Option<PathBuf>,
        #[arg(long)]
        mock_local: bool,
        /// Test mode: route translated Live audio through Sonlo Virtual Mic (when loaded) or
        /// directly to the default system speakers so the user can hear audible feedback.
        #[arg(long)]
        monitor_speakers: bool,
    },
    /// Inspect driver isolation (visible read-only mic + hidden writer) and run real loopback.
    #[command(name = "p0-4")]
    P04 {
        /// Optional PCM16 mono WAV to feed into Sonlo Virtual Mic Writer (default: 1.5s 440Hz tone).
        #[arg(long)]
        wav_in: Option<PathBuf>,
        /// Test mode: route audio captured from Sonlo Virtual Mic straight to the default speakers.
        #[arg(long)]
        monitor_speakers: bool,
        /// Only inspect `CoreAudio` driver registration without running audio loopback.
        #[arg(long)]
        inspect_only: bool,
    },
    /// >15 min live reconnect & fault injection probe.
    #[command(name = "p0-2")]
    P02 {
        /// Live AI provider identifier ("gemini", "microsoft", "openai", "custom"; honors `SONLO_AI_PROVIDER`).
        #[arg(long)]
        provider: Option<String>,
        #[arg(long, default_value = "en")]
        target_lang: String,
        #[arg(long, default_value_t = 960)]
        duration_secs: u64,
        #[arg(long)]
        api_key_file: Option<PathBuf>,
        /// Optional path to a `.env` file with provider-scoped API keys (default: ./.env).
        #[arg(long)]
        env_file: Option<PathBuf>,
        #[arg(long)]
        mock_local: bool,
    },
    /// 7-group billing & per-modality `LiveUsageMetadata` verification.
    #[command(name = "p0-3")]
    P03 {
        /// Live AI provider identifier ("gemini", "microsoft", "openai", "custom"; honors `SONLO_AI_PROVIDER`).
        #[arg(long)]
        provider: Option<String>,
        #[arg(long, default_value = "en")]
        target_lang: String,
        #[arg(long)]
        api_key_file: Option<PathBuf>,
        /// Optional path to a `.env` file with provider-scoped API keys (default: ./.env).
        #[arg(long)]
        env_file: Option<PathBuf>,
        #[arg(long)]
        mock_local: bool,
    },
    /// Rolling 300 ms pre-roll buffer synthetic benchmark & real physical mic capture.
    #[command(name = "p0-5")]
    P05 {
        #[arg(long)]
        synthetic: bool,
        #[arg(long)]
        capture_mic: Option<u64>,
    },
    /// Half-open TCP blackhole detection, passthrough clock-drift & concurrent lock silence.
    #[command(name = "p0-6")]
    P06 {
        #[arg(long)]
        mock_local: bool,
    },
    /// Inspect local inputs, anti-loopback rules, and the default output route.
    Devices,
    /// Inspect provider-scoped API key configuration status (Gemini, Microsoft, `OpenAI`, Custom) without printing secrets.
    Providers {
        /// Optional path to a `.env` file to inspect (default: ./.env).
        #[arg(long)]
        env_file: Option<PathBuf>,
    },
    /// Full-chain interactive & signal-driven Push-to-Talk simulator (Spacebar / SIGUSR1 / SIGUSR2).
    #[command(name = "ptt")]
    Ptt {
        /// Local reference recording for personal voice conversion.
        #[arg(long, conflicts_with = "voice", value_name = "WAV")]
        personal_voice_reference: Option<PathBuf>,
        #[arg(long, value_name = "DIR")]
        xvc_runtime: Option<PathBuf>,
        #[arg(long,default_value="160",value_parser=["160","200"])]
        voice_step_ms: String,
        #[arg(long)]
        voice: Option<String>,
        #[command(flatten)]
        translation: Box<TranslationArgs>,
        /// Live AI provider identifier ("gemini", "microsoft", "openai", "custom"; honors `SONLO_AI_PROVIDER`).
        #[arg(long)]
        provider: Option<String>,
        /// Custom Live AI WebSocket endpoint URL (also honors `SONLO_AI_ENDPOINT_URL`).
        #[arg(long)]
        endpoint_url: Option<String>,
        #[arg(long, default_value = "en")]
        target_lang: String,
        /// Optional BCP-47 input/source language hint (e.g., "zh-CN", "ja-JP", "en-US"; also honors `SONLO_AI_SOURCE_LANG`).
        #[arg(long)]
        source_lang: Option<String>,
        /// Optional physical microphone name substring to capture instead of system default (e.g., "`MacBook` Pro").
        #[arg(long)]
        input_device: Option<String>,
        /// Acoustic echo cancellation mode (honors `SONLO_AEC_MODE`, defaults to auto).
        #[arg(long, value_name = "auto|on|off")]
        aec: Option<String>,
        /// `VoiceProcessingIO` ducking level (honors `SONLO_AEC_DUCKING`, defaults to default).
        #[arg(long, value_name = "default|min|mid|max")]
        aec_ducking: Option<String>,
        /// Disable `VoiceProcessingIO` automatic gain control.
        #[arg(long)]
        no_aec_agc: bool,
        /// Use standard `VoiceProcessingIO` ducking.
        #[arg(long)]
        no_advanced_ducking: bool,
        /// Optional directory to save per-turn 16 kHz input & 24 kHz output WAV recordings for diagnostics.
        #[arg(long)]
        dump_audio_dir: Option<PathBuf>,
        #[arg(long)]
        api_key_file: Option<PathBuf>,
        /// Optional path to a `.env` file with provider-scoped API keys (default: ./.env).
        #[arg(long)]
        env_file: Option<PathBuf>,
        #[arg(long)]
        mock_local: bool,
        /// Test mode: monitor Sonlo Virtual Mic loopback output live on default speakers.
        #[arg(long)]
        monitor_speakers: bool,
        /// Keyboard PTT interaction mode: "hold" (hold Spacebar to speak) or "toggle" (press Space to start/stop).
        #[arg(long, default_value = "hold")]
        mode: String,
        /// Key-repeat inactivity release window (ms) in "hold" mode.
        #[arg(long, default_value_t = 550)]
        hold_timeout_ms: u64,
        /// Optional WAV file(s) fed while PTT is held (repeat for per-turn playlist; auto-resampled to 16 kHz).
        #[arg(long)]
        input_wav: Vec<PathBuf>,
        /// Optional turn count after which the simulator exits cleanly (useful for scripted E2E tests).
        #[arg(long)]
        auto_exit_after_turns: Option<usize>,
    },
}

fn resolve_cli_provider(
    cli_provider: Option<String>,
    env_file: Option<&PathBuf>,
) -> Result<sonlo_ai::AiProviderKind> {
    let raw = cli_provider
        .or_else(|| sonlo_ai::resolve_setting("SONLO_AI_PROVIDER", env_file.map(PathBuf::as_path)));
    match raw {
        Some(name) => Ok(sonlo_ai::AiProviderKind::parse(&name)?),
        None => Ok(sonlo_ai::AiProviderKind::default()),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let cli = Cli::parse();
    let report = match cli.command {
        Commands::P01 {
            translation,
            provider,
            target_lang,
            wav_in,
            wav_out,
            api_key_file,
            env_file,
            mock_local,
            monitor_speakers,
        } => {
            let provider_kind = resolve_cli_provider(provider, env_file.as_ref())?;
            probes::run_p0_1(
                probes::ProbeAuthOptions {
                    provider: provider_kind,
                    api_key_file: api_key_file.as_ref(),
                    env_file: env_file.as_ref(),
                    mock_local,
                },
                &translation.resolve(env_file.as_deref())?,
                &target_lang,
                wav_in.as_ref(),
                wav_out.as_ref(),
                monitor_speakers,
            )
            .await?
        }
        Commands::P04 {
            wav_in,
            monitor_speakers,
            inspect_only,
        } => probes::run_p0_4(wav_in.as_ref(), monitor_speakers, inspect_only)?,
        Commands::P02 {
            provider,
            target_lang,
            duration_secs,
            api_key_file,
            env_file,
            mock_local,
        } => {
            let provider_kind = resolve_cli_provider(provider, env_file.as_ref())?;
            probes::run_p0_2(
                provider_kind,
                &target_lang,
                duration_secs,
                api_key_file.as_ref(),
                env_file.as_ref(),
                mock_local,
            )
            .await?
        }
        Commands::P03 {
            provider,
            target_lang,
            api_key_file,
            env_file,
            mock_local,
        } => {
            let provider_kind = resolve_cli_provider(provider, env_file.as_ref())?;
            probes::run_p0_3(
                provider_kind,
                &target_lang,
                api_key_file.as_ref(),
                env_file.as_ref(),
                mock_local,
            )
            .await?
        }
        Commands::P05 {
            synthetic,
            capture_mic,
        } => probes::run_p0_5(synthetic, capture_mic)?,
        Commands::P06 { mock_local } => probes::run_p0_6(mock_local).await?,
        Commands::Devices => probes::run_devices()?,
        Commands::Providers { env_file } => probes::run_providers(env_file.as_ref())?,
        Commands::Ptt {
            personal_voice_reference,
            xvc_runtime,
            voice_step_ms,
            voice,
            translation,
            provider,
            endpoint_url,
            target_lang,
            source_lang,
            input_device,
            aec,
            aec_ducking,
            no_aec_agc,
            no_advanced_ducking,
            dump_audio_dir,
            api_key_file,
            env_file,
            mock_local,
            monitor_speakers,
            mode,
            hold_timeout_ms,
            input_wav,
            auto_exit_after_turns,
        } => {
            let ptt_mode = match mode.to_ascii_lowercase().as_str() {
                "toggle" => ptt::PttInputMode::Toggle,
                _ => ptt::PttInputMode::Hold,
            };
            let provider_kind = resolve_cli_provider(provider, env_file.as_ref())?;
            let resolved_source_lang = source_lang
                .or_else(|| sonlo_ai::resolve_setting("SONLO_AI_SOURCE_LANG", env_file.as_deref()));
            let aec_config = AecConfig {
                mode: aec
                    .or_else(|| sonlo_ai::resolve_setting("SONLO_AEC_MODE", env_file.as_deref()))
                    .as_deref()
                    .map(AecMode::parse)
                    .transpose()?
                    .unwrap_or_default(),
                ducking_level: aec_ducking
                    .or_else(|| sonlo_ai::resolve_setting("SONLO_AEC_DUCKING", env_file.as_deref()))
                    .as_deref()
                    .map(AecDuckingLevel::parse)
                    .transpose()?
                    .unwrap_or_default(),
                agc_enabled: !no_aec_agc,
                advanced_ducking: !no_advanced_ducking,
            };
            let translation = translation.resolve(env_file.as_deref())?;
            if personal_voice_reference.is_some()
                && translation.pipeline != TranslationPipeline::LivePrompt
            {
                anyhow::bail!("--personal-voice-reference requires --pipeline live-prompt");
            }
            Box::pin(ptt::run_ptt_simulation(ptt::PttCliOptions {
                personal_voice_reference,
                xvc_runtime,
                tier: if voice_step_ms == "200" {
                    sonlo_runtime::voice_stage::StepTier::Steady200
                } else {
                    sonlo_runtime::voice_stage::StepTier::LowLatency160
                },
                voice_name: voice
                    .as_deref()
                    .map(|name| {
                        sonlo_ai::GeminiVoice::new(name)
                            .ok_or_else(|| anyhow::anyhow!("invalid Gemini voice"))
                    })
                    .transpose()?,
                pipeline: translation.pipeline,
                system_prompt: translation.system_prompt,
                terms_prompt: translation.terms_prompt,
                provider: provider_kind,
                model: translation.model_id,
                endpoint_url,
                target_lang,
                source_lang: resolved_source_lang,
                input_device,
                aec_config,
                dump_audio_dir,
                api_key_file,
                env_file,
                mock_local,
                monitor_speakers,
                mode: ptt_mode,
                hold_timeout_ms,
                input_wav,
                auto_exit_after_turns,
            }))
            .await?
        }
    };

    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

/// [TC-CLI-080] Reference mode is exclusive and accepts only supported step sizes.
#[test]
fn personal_voice_options_reject_conflicts() {
    let args = [
        "sonlo-cli",
        "ptt",
        "--personal-voice-reference",
        "ref.wav",
        "--xvc-runtime",
        "runtime",
    ];
    for (key, value, ok) in [
        ("--voice", "Kore", false),
        ("--voice-step-ms", "180", false),
        ("--voice-step-ms", "160", true),
        ("--voice-step-ms", "200", true),
    ] {
        assert_eq!(
            Cli::try_parse_from(args.into_iter().chain([key, value])).is_ok(),
            ok
        );
    }
}
