//! Provider-scoped API key & credential resolution (`sonlo-ai`).
//!
//! Enforces strict provider isolation so each AI provider (Gemini, Microsoft, `OpenAI`, Custom)
//! resolves only its own credentials and authentication headers without cross-provider leakage.
//! Secret values are held exclusively in `Zeroizing<String>` and are never serialized or logged.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use thiserror::Error;
use zeroize::Zeroizing;

use crate::client::AiProviderKind;

/// Deprecated provider-agnostic environment variable name rejected in favor of provider-scoped keys.
pub const LEGACY_GENERIC_API_KEY_ENV: &str = "SONLO_AI_API_KEY";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialSource {
    MockLocal,
    KeyFile(PathBuf),
    ProcessEnv(&'static str),
    DotEnv { path: PathBuf, key: &'static str },
}

impl CredentialSource {
    pub fn label(&self) -> String {
        match self {
            Self::MockLocal => "mock-local".to_string(),
            Self::KeyFile(p) => format!("file:{}", p.display()),
            Self::ProcessEnv(var) => format!("env:{var}"),
            Self::DotEnv { path, key } => format!("dotenv:{}:{key}", path.display()),
        }
    }
}

/// Resolved provider-scoped API key wrapped in `Zeroizing<String>`.
pub struct ResolvedApiKey {
    pub provider: AiProviderKind,
    pub key: Zeroizing<String>,
    pub source: CredentialSource,
}

impl std::fmt::Debug for ResolvedApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolvedApiKey")
            .field("provider", &self.provider)
            .field("source", &self.source)
            .field("key", &"<redacted>")
            .finish()
    }
}

/// Non-secret diagnostic status for one provider's credential configuration.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ProviderCredentialStatus {
    pub provider: &'static str,
    pub display_name: &'static str,
    pub configured: bool,
    pub source: Option<String>,
    pub accepted_env_vars: &'static [&'static str],
    pub auth_header_name: &'static str,
    pub region_env_vars: &'static [&'static str],
    pub region_configured: bool,
    pub region_source: Option<String>,
}

#[derive(Debug, Error)]
pub enum CredentialError {
    #[error("failed to read API key file {path}: {source}")]
    ReadKeyFile {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("API key file {0} is empty")]
    EmptyKeyFile(PathBuf),
    #[error("failed to read env file {path}: {source}")]
    ReadEnvFile {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(
        "missing API key for provider '{provider}'. Set one of {expected_vars:?} (in environment or .env) or pass --api-key-file <file>. Legacy generic '{legacy}' was detected but is not shared across providers — please rename it to a provider-specific variable."
    )]
    LegacyGenericKeyNotShared {
        provider: &'static str,
        expected_vars: &'static [&'static str],
        legacy: &'static str,
    },
    #[error(
        "missing API key for provider '{provider}'. Set one of {expected_vars:?} (in environment or .env), pass --api-key-file <file>, or use --mock-local"
    )]
    Missing {
        provider: &'static str,
        expected_vars: &'static [&'static str],
    },
}

/// Resolves the default `.env` path (`./.env`) if no explicit path is supplied.
pub fn default_dotenv_path() -> PathBuf {
    PathBuf::from(".env")
}

/// Parses a `.env` file into a map of `KEY -> Zeroizing<String>` without modifying process env.
/// Supports `KEY=VALUE`, `export KEY=VALUE`, single/double-quoted values, and `#` comments.
pub fn parse_dotenv_str(content: &str) -> HashMap<String, Zeroizing<String>> {
    let mut map = HashMap::new();
    for raw_line in content.lines() {
        let mut line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("export ") {
            line = rest.trim();
        }
        let Some((raw_k, raw_v)) = line.split_once('=') else {
            continue;
        };
        let key = raw_k.trim();
        if key.is_empty() {
            continue;
        }
        let mut val = raw_v.trim();
        if val.len() >= 2
            && ((val.starts_with('"') && val.ends_with('"'))
                || (val.starts_with('\'') && val.ends_with('\'')))
        {
            val = &val[1..val.len() - 1];
        } else if let Some(idx) = val.find(" #") {
            val = val[..idx].trim_end();
        }
        if !val.is_empty() {
            map.insert(key.to_string(), Zeroizing::new(val.to_string()));
        }
    }
    map
}

type DotEnvMap = HashMap<String, Zeroizing<String>>;
type LoadedDotEnv = (PathBuf, DotEnvMap);

fn load_dotenv_map(
    explicit_env_file: Option<&Path>,
) -> Result<Option<LoadedDotEnv>, CredentialError> {
    if let Some(path) = explicit_env_file {
        let raw = std::fs::read_to_string(path).map_err(|source| CredentialError::ReadEnvFile {
            path: path.to_path_buf(),
            source,
        })?;
        return Ok(Some((path.to_path_buf(), parse_dotenv_str(&raw))));
    }

    let default_path = default_dotenv_path();
    if default_path.is_file() {
        let raw = std::fs::read_to_string(&default_path).map_err(|source| {
            CredentialError::ReadEnvFile {
                path: default_path.clone(),
                source,
            }
        })?;
        return Ok(Some((default_path, parse_dotenv_str(&raw))));
    }

    Ok(None)
}

/// Reads an optional non-secret setting (e.g. `SONLO_AI_PROVIDER`, `SONLO_AI_MODEL`) from
/// process environment first, then from the optional `.env` file.
pub fn resolve_setting(var_name: &str, env_file: Option<&Path>) -> Option<String> {
    if let Ok(val) = std::env::var(var_name) {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if let Ok(Some((_, map))) = load_dotenv_map(env_file) {
        if let Some(val) = map.get(var_name) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// Resolves a provider-scoped API key strictly for `provider`.
///
/// Precedence:
/// 1. `mock_local == true` -> deterministic `"mock-local-key"`
/// 2. Explicit `api_key_file` (`--api-key-file`)
/// 3. Process environment variables in `provider.api_key_env_vars()`
/// 4. Local `.env` (or explicit `env_file`) entries in `provider.api_key_env_vars()`
///
/// Never cross-reads another provider's key or a legacy undifferentiated `SONLO_AI_API_KEY`.
pub fn resolve_provider_api_key(
    provider: AiProviderKind,
    api_key_file: Option<&Path>,
    env_file: Option<&Path>,
    mock_local: bool,
) -> Result<ResolvedApiKey, CredentialError> {
    let dotenv = load_dotenv_map(env_file)?;
    resolve_provider_api_key_with_lookup(
        provider,
        api_key_file,
        mock_local,
        |name| std::env::var(name).ok().map(Zeroizing::new),
        dotenv.as_ref().map(|(p, m)| (p.as_path(), m)),
    )
}

/// Pure testable resolver accepting custom environment & dotenv maps (no global env mutation needed).
#[allow(clippy::implicit_hasher)] // Keeps `None` callers free of BuildHasher turbofish annotations.
pub fn resolve_provider_api_key_with_lookup<F>(
    provider: AiProviderKind,
    api_key_file: Option<&Path>,
    mock_local: bool,
    mut env_lookup: F,
    dotenv: Option<(&Path, &HashMap<String, Zeroizing<String>>)>,
) -> Result<ResolvedApiKey, CredentialError>
where
    F: FnMut(&str) -> Option<Zeroizing<String>>,
{
    if mock_local {
        return Ok(ResolvedApiKey {
            provider,
            key: Zeroizing::new("mock-local-key".to_string()),
            source: CredentialSource::MockLocal,
        });
    }

    if let Some(path) = api_key_file {
        let raw = std::fs::read_to_string(path).map_err(|source| CredentialError::ReadKeyFile {
            path: path.to_path_buf(),
            source,
        })?;
        let trimmed = raw.trim().to_string();
        if trimmed.is_empty() {
            return Err(CredentialError::EmptyKeyFile(path.to_path_buf()));
        }
        return Ok(ResolvedApiKey {
            provider,
            key: Zeroizing::new(trimmed),
            source: CredentialSource::KeyFile(path.to_path_buf()),
        });
    }

    let expected_vars = provider.api_key_env_vars();

    // 1. Check process environment variables strictly scoped to `provider`.
    for &var in expected_vars {
        if let Some(val) = env_lookup(var) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Ok(ResolvedApiKey {
                    provider,
                    key: Zeroizing::new(trimmed.to_string()),
                    source: CredentialSource::ProcessEnv(var),
                });
            }
        }
    }

    // 2. Check `.env` strictly scoped to `provider`.
    if let Some((path, map)) = dotenv {
        for &var in expected_vars {
            if let Some(val) = map.get(var) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return Ok(ResolvedApiKey {
                        provider,
                        key: Zeroizing::new(trimmed.to_string()),
                        source: CredentialSource::DotEnv {
                            path: path.to_path_buf(),
                            key: var,
                        },
                    });
                }
            }
        }
    }

    // Detect legacy undifferentiated SONLO_AI_API_KEY and give a clear migration error.
    let legacy_present = env_lookup(LEGACY_GENERIC_API_KEY_ENV)
        .is_some_and(|v| !v.trim().is_empty())
        || dotenv.is_some_and(|(_, m)| {
            m.get(LEGACY_GENERIC_API_KEY_ENV)
                .is_some_and(|v| !v.trim().is_empty())
        });
    if legacy_present {
        return Err(CredentialError::LegacyGenericKeyNotShared {
            provider: provider.as_str(),
            expected_vars,
            legacy: LEGACY_GENERIC_API_KEY_ENV,
        });
    }

    Err(CredentialError::Missing {
        provider: provider.as_str(),
        expected_vars,
    })
}

/// Inspects credential readiness for every supported AI provider without revealing any secret bytes.
pub fn inspect_all_providers(
    env_file: Option<&Path>,
) -> Result<Vec<ProviderCredentialStatus>, CredentialError> {
    let dotenv = load_dotenv_map(env_file)?;
    Ok(inspect_all_providers_with_lookup(
        |name| std::env::var(name).ok().map(Zeroizing::new),
        dotenv.as_ref().map(|(p, m)| (p.as_path(), m)),
    ))
}

#[allow(clippy::implicit_hasher)] // Keeps `None` callers free of BuildHasher turbofish annotations.
pub fn inspect_all_providers_with_lookup<F>(
    mut env_lookup: F,
    dotenv: Option<(&Path, &HashMap<String, Zeroizing<String>>)>,
) -> Vec<ProviderCredentialStatus>
where
    F: FnMut(&str) -> Option<Zeroizing<String>>,
{
    AiProviderKind::all()
        .iter()
        .map(|&provider| {
            let resolved = resolve_provider_api_key_with_lookup(
                provider,
                None,
                false,
                &mut env_lookup,
                dotenv,
            )
            .ok();

            let mut region_source = None;
            for &rvar in provider.region_env_vars() {
                if env_lookup(rvar).is_some_and(|v| !v.trim().is_empty()) {
                    region_source = Some(format!("env:{rvar}"));
                    break;
                }
            }
            if region_source.is_none() {
                if let Some((path, map)) = dotenv {
                    for &rvar in provider.region_env_vars() {
                        if map.get(rvar).is_some_and(|v| !v.trim().is_empty()) {
                            region_source = Some(format!("dotenv:{}:{rvar}", path.display()));
                            break;
                        }
                    }
                }
            }

            ProviderCredentialStatus {
                provider: provider.as_str(),
                display_name: provider.display_name(),
                configured: resolved.is_some(),
                source: resolved.map(|r| r.source.label()),
                accepted_env_vars: provider.api_key_env_vars(),
                auth_header_name: provider.auth_header_name(),
                region_env_vars: provider.region_env_vars(),
                region_configured: region_source.is_some(),
                region_source,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDirGuard(std::path::PathBuf);

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// [TC-AI-008] [F2-AC1] [Credentials]
    #[test]
    fn dotenv_parser_key_file_errors_mock_precedence_and_debug_redaction() {
        let parsed = parse_dotenv_str(
            r#"
            # Leading comment
            export GEMINI_API_KEY='single-quoted-key'
            OPENAI_API_KEY="double-quoted-key"
            MICROSOFT_REGION=eastus # inline comment
            EMPTY_VAL=
            MALFORMED_LINE_WITHOUT_EQUALS
            "#,
        );
        assert_eq!(parsed["GEMINI_API_KEY"].as_str(), "single-quoted-key");
        assert_eq!(parsed["OPENAI_API_KEY"].as_str(), "double-quoted-key");
        assert_eq!(parsed["MICROSOFT_REGION"].as_str(), "eastus");
        assert!(!parsed.contains_key("EMPTY_VAL"));

        // mock_local always takes highest precedence
        let mocked = resolve_provider_api_key_with_lookup(
            AiProviderKind::GeminiLive,
            None,
            true,
            |_| None,
            None,
        )
        .expect("mock_local succeeds without secrets");
        assert_eq!(mocked.source, CredentialSource::MockLocal);
        assert_eq!(mocked.key.as_str(), "mock-local-key");

        // KeyFile valid / empty / missing error handling + Debug redaction
        let dir = TempDirGuard(
            std::env::temp_dir().join(format!("sonlo_cred_l0_{}", std::process::id())),
        );
        let _ = std::fs::create_dir_all(&dir.0);

        let key_file = dir.0.join("gemini.key");
        std::fs::write(&key_file, "  super-secret-file-key \n").unwrap();
        let resolved = resolve_provider_api_key_with_lookup(
            AiProviderKind::GeminiLive,
            Some(&key_file),
            false,
            |_| None,
            None,
        )
        .expect("read key file");
        assert_eq!(resolved.key.as_str(), "super-secret-file-key");
        let debug_str = format!("{resolved:?}");
        assert!(debug_str.contains("<redacted>"));
        assert!(!debug_str.contains("super-secret-file-key"));

        let empty_file = dir.0.join("empty.key");
        std::fs::write(&empty_file, "   \n").unwrap();
        let err_empty = resolve_provider_api_key_with_lookup(
            AiProviderKind::GeminiLive,
            Some(&empty_file),
            false,
            |_| None,
            None,
        )
        .expect_err("empty key file fails");
        assert!(matches!(err_empty, CredentialError::EmptyKeyFile(_)));

        let missing_file = dir.0.join("missing.key");
        let err_missing = resolve_provider_api_key_with_lookup(
            AiProviderKind::GeminiLive,
            Some(&missing_file),
            false,
            |_| None,
            None,
        )
        .expect_err("missing key file fails");
        assert!(matches!(err_missing, CredentialError::ReadKeyFile { .. }));
    }
}
